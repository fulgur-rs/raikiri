use super::*;
use anyrender::Scene;
use anyrender::recording::RenderCommand;
use raikiri_dom::Document;
use raikiri_style::property::ContentComponent;
use raikiri_style::{ComputedLengthPercentage, build_rule_tree, cascade};
use raikiri_traits::PaintRect;

mod border_shape_tests;
mod canvas_sharing_tests;
mod conic_budget_tests;
mod empty_clip_tests;
mod fixed_generated_box_tests;
mod gradient_tests;
mod image_sharing_tests;
mod inline_block_page_lines_tests;
mod marker_image_line_tests;
mod page_area_line_cut_tests;
mod page_named_string_tests;

/// The conic gradient a computed `background-image` holds.
fn conic_of(
    image: &raikiri_style::property::BackgroundImage,
) -> raikiri_style::property::ConicGradient {
    match image {
        raikiri_style::property::BackgroundImage::Gradient(gradient) => match &**gradient {
            raikiri_style::property::Gradient::Conic(conic) => conic.clone(),
            other => panic!("expected conic, got {other:?}"),
        },
        other => panic!("expected conic, got {other:?}"),
    }
}

#[test]
fn vertical_align_length_uses_css_raise_lower_sign_in_y_down_space() {
    assert_eq!(
        vertical_align_shift_px(
            VerticalAlign::Length(Length::Px(96.0)),
            DisplayValue::Inline,
            16.0,
        ),
        -96.0
    );
    assert_eq!(
        vertical_align_shift_px(
            VerticalAlign::Length(Length::Px(-12.0)),
            DisplayValue::InlineBlock,
            16.0,
        ),
        12.0
    );
    assert_eq!(
        vertical_align_shift_px(
            VerticalAlign::Length(Length::Px(96.0)),
            DisplayValue::Block,
            16.0,
        ),
        0.0
    );
}

fn list_fixture(
    first_style: &str,
    second_style: &str,
    marker_stylesheet: Option<&str>,
) -> (Document, CascadeResult, usize, usize) {
    let mut document = Document::new();
    if let Some(stylesheet) = marker_stylesheet {
        let style = document.append_element(Some(document.root_index()), "style", None::<&str>);
        document.append_text(style, stylesheet);
    }
    let first = document.append_element(Some(document.root_index()), "li", Some(first_style));
    let second = document.append_element(Some(document.root_index()), "li", Some(second_style));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    (document, cascade, first, second)
}

#[test]
fn generated_content_resolves_dom_attributes_and_fallbacks() {
    let mut document = Document::new();
    let element =
        document.append_element(Some(document.root_index()), "div", Some("display:block"));
    document.set_element_attributes(element, vec![("data-value".into(), "Actual".into())]);
    let components = vec![
        ContentComponent::AttrFallback {
            name: "missing".into(),
            fallback: Some("Fallback".into()),
        },
        ContentComponent::Literal(" ".into()),
        ContentComponent::Attr {
            name: "data-value".into(),
        },
        ContentComponent::Literal(" ".into()),
        ContentComponent::AttrFallback {
            name: "missing-invalid".into(),
            fallback: None,
        },
    ];
    let registry = CounterStyleRegistry::new();
    let rendered = raikiri_dom::generated_content::content_components_to_text_with_quotes(
        &document,
        element,
        &components,
        &[] as &[(&str, &str)],
        false,
        &raikiri_dom::CounterSnapshot::default(),
        &registry,
    );
    assert_eq!(rendered.as_deref(), Some("Fallback Actual "));
}

#[test]
fn marker_render_info_uses_author_content_and_falls_back_to_list_style() {
    let (document, cascade, first, second) = list_fixture(
        "display: list-item; list-style-type: decimal",
        "display: list-item; list-style-type: none",
        Some(r##"li::marker { content: "#"; color: blue }"##),
    );
    let (_, content) = marker_render_info(&document, &cascade, first).expect("marker info");
    assert_eq!(content, "#");
    let (_, content) = marker_render_info(&document, &cascade, second)
        .expect("marker rule supplies content even when list-style is none");
    assert_eq!(content, "#");

    let (document, cascade, first, second) = list_fixture(
        "display: list-item; list-style-type: decimal",
        "display: list-item; list-style-type: none",
        None,
    );
    let (_, content) = marker_render_info(&document, &cascade, first).expect("fallback marker");
    assert_eq!(content, "1. ");
    assert!(marker_render_info(&document, &cascade, second).is_none());

    let (document, cascade, first, _) = list_fixture(
        "display: list-item; list-style-type: decimal; counter-reset: list-item 9",
        "display: list-item",
        None,
    );
    let (_, content) = marker_render_info(&document, &cascade, first)
        .expect("explicit list-item counter fallback marker");
    // The item's own implicit increment follows its reset (CSS Lists 3 §4.6).
    assert_eq!(content, "10. ");

    let (document, cascade, first, _) = list_fixture(
        "display: list-item; list-style-type: disc",
        "display: list-item",
        Some("li::marker { display: none }"),
    );
    let (_, content) = marker_render_info(&document, &cascade, first)
        .expect("author display does not suppress the marker");
    assert_eq!(content, "• ");
}

#[test]
fn generated_pseudo_metrics_preserve_before_after_order() {
    let (document, cascade, first, _) = list_fixture(
        "display: list-item",
        "display: list-item",
        Some(r##"li::before { content: "A " } li::after { content: "B" }"##),
    );
    let snapshots = raikiri_dom::compact_counter_snapshots(&document, &cascade)
        .expect("test counter snapshots stay within budget");
    assert!(
        generated_pseudo_text_height(
            &document,
            &cascade,
            first,
            raikiri_style::PseudoElem::Before,
            &snapshots
        ) > 0.0
    );
    assert!(
        generated_pseudo_text_height(
            &document,
            &cascade,
            first,
            raikiri_style::PseudoElem::After,
            &snapshots
        ) > 0.0
    );

    let mut scene = Scene::new();
    let before_advance = paint_generated_pseudo(
        &mut scene,
        &document,
        &cascade,
        first,
        raikiri_style::PseudoElem::Before,
        0.0,
        0.0,
        200.0,
        30.0,
        &snapshots,
    );
    let after_start = scene.commands.len();
    assert!(before_advance > 0.0);
    let _ = paint_generated_pseudo(
        &mut scene,
        &document,
        &cascade,
        first,
        raikiri_style::PseudoElem::After,
        before_advance,
        0.0,
        200.0 - before_advance,
        30.0,
        &snapshots,
    );
    assert!(scene.commands.len() > after_start);

    let (document, cascade, first, _) = list_fixture(
        "display: list-item",
        "display: list-item",
        Some(r##"li::before { display: none; content: "hidden" }"##),
    );
    let snapshots = raikiri_dom::compact_counter_snapshots(&document, &cascade)
        .expect("test counter snapshots stay within budget");
    assert_eq!(
        generated_pseudo_text_height(
            &document,
            &cascade,
            first,
            raikiri_style::PseudoElem::Before,
            &snapshots
        ),
        0.0
    );
    let mut hidden_scene = Scene::new();
    assert_eq!(
        paint_generated_pseudo(
            &mut hidden_scene,
            &document,
            &cascade,
            first,
            raikiri_style::PseudoElem::Before,
            0.0,
            0.0,
            200.0,
            30.0,
            &snapshots,
        ),
        0.0
    );
}

#[test]
fn paint_document_skips_hidden_table_decoration() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let table = document.append_element(
            Some(body),
            "table",
            Some(
                "display: table; width: 100px; height: 100px; box-sizing: border-box; border: 20px solid red; border-collapse: collapse; visibility: hidden",
            ),
        );
    let row = document.append_element(Some(table), "tr", Some("display: table-row"));
    document.append_element(Some(row), "td", Some("display: table-cell"));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    raikiri_dom::layout_single_page(&mut document, &cascade, PageBox::A4).expect("layout Ok");

    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &document, &cascade, PageBox::A4).expect("paint succeeds");
    let draws = scene
        .commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::Fill(_) | RenderCommand::Stroke(_)))
        .count();
    // The only draw is the page canvas; the hidden table's border is absent.
    assert_eq!(draws, 1);
}

#[test]
fn paint_document_orders_literal_pseudos_around_direct_text() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let head = document.append_element(Some(html), "head", None::<&str>);
    let style = document.append_element(Some(head), "style", None::<&str>);
    document.append_text(
        style,
        r##"div::before { content: "BEFORE " } div::after { content: " AFTER" }"##,
    );
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let div = document.append_element(Some(body), "div", Some("display:block"));
    document.append_text(div, "BODY");
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    raikiri_dom::layout_single_page(&mut document, &cascade, PageBox::A4).expect("layout Ok");

    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &document, &cascade, PageBox::A4).expect("paint succeeds");
    let glyph_x: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::GlyphRun(glyph_run) => Some(
                glyph_run.transform.as_coeffs()[4]
                    + glyph_run
                        .glyphs
                        .first()
                        .map_or(0.0, |glyph| f64::from(glyph.x)),
            ),
            _ => None,
        })
        .collect();
    assert!(
        glyph_x.len() >= 3,
        // cov:ignore: assert! diagnostic is only evaluated on failure
        "expected before, text, and after glyph runs"
    );
    let last_three = &glyph_x[glyph_x.len() - 3..];
    assert!(
        last_three[0] < last_three[1] && last_three[1] < last_three[2],
        // cov:ignore: assert! diagnostic is only evaluated on failure
        "literal pseudo/text runs must advance in source order: {last_three:?}"
    );
}

#[test]
fn paint_document_offsets_generated_counter_inline_siblings() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let head = document.append_element(Some(html), "head", None::<&str>);
    let style = document.append_element(Some(head), "style", None::<&str>);
    document.append_text(
            style,
            r##"div { counter-reset: c } div span { counter-increment: c } div span::before { content: counter(c) } div span::after { display: none; content: "hidden" }"##,
        );
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let test = document.append_element(Some(body), "div", Some("display:block"));
    document.append_text(test, "\n");
    document.append_element(Some(test), "span", None::<&str>);
    document.append_text(test, "\n");
    document.append_element(Some(test), "span", None::<&str>);

    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    raikiri_dom::layout_single_page(&mut document, &cascade, PageBox::A4).expect("layout Ok");

    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &document, &cascade, PageBox::A4).expect("paint succeeds");
    assert!(
        scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::GlyphRun(_)))
    );
}

#[test]
fn paint_document_expands_auto_height_for_empty_pseudo_box() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let head = document.append_element(Some(html), "head", None::<&str>);
    let style = document.append_element(Some(head), "style", None::<&str>);
    document.append_text(
        style,
        r##"div { border: 2px solid black } div::before { content: "A" }"##,
    );
    let body = document.append_element(Some(html), "body", Some("display:block"));
    document.append_element(Some(body), "div", Some("display:block"));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    raikiri_dom::layout_single_page(&mut document, &cascade, PageBox::A4).expect("layout Ok");

    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &document, &cascade, PageBox::A4).expect("paint succeeds");
    assert!(
        scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::GlyphRun(_)))
    );
}

#[test]
fn paint_generated_pseudo_emits_counter_content() {
    let (document, cascade, first, _) = list_fixture(
        "display: list-item; counter-reset: marker 3",
        "display: list-item",
        Some(r##"li::before { content: counter(marker) }"##),
    );
    let snapshots = raikiri_dom::compact_counter_snapshots(&document, &cascade)
        .expect("test counter snapshots stay within budget");
    let mut scene = Scene::new();
    paint_generated_pseudo(
        &mut scene,
        &document,
        &cascade,
        first,
        raikiri_style::PseudoElem::Before,
        0.0,
        0.0,
        200.0,
        30.0,
        &snapshots,
    );
    assert!(
        scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::GlyphRun(_)))
    );
}

#[test]
fn paint_list_marker_emits_text_and_honors_display_none() {
    let (document, cascade, first, second) = list_fixture(
        "display: list-item; list-style-type: disc; list-style-position: outside",
        "display: list-item; list-style-type: none",
        None,
    );
    let mut scene = Scene::new();
    paint_list_marker(
        &mut scene, &document, &cascade, first, 0.0, 0.0, 200.0, 30.0, 0.0,
    );
    assert!(
        scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::GlyphRun(_)))
    );
    let before = scene.commands.len();
    paint_list_marker(
        &mut scene, &document, &cascade, second, 0.0, 0.0, 200.0, 30.0, 0.0,
    );
    assert_eq!(scene.commands.len(), before);

    // Inside markers use the DOM bridge's reserved gutter. A bullet starts
    // 1px in, as Chromium's does.
    let (document, cascade, first, _) = list_fixture(
        "display: list-item; list-style-position: inside",
        "display: list-item",
        None,
    );
    let mut inside = Scene::new();
    paint_list_marker(
        &mut inside,
        &document,
        &cascade,
        first,
        0.0,
        0.0,
        200.0,
        30.0,
        0.0,
    );
    assert_eq!(glyph_xs(&inside).first(), Some(&1.0));

    // Empty generated content and a zero-sized marker both fail closed
    // before a glyph command is emitted.
    let (document, cascade, first, _) = list_fixture(
        "display: list-item",
        "display: list-item",
        Some(r##"li::marker { content: none }"##),
    );
    let (_, content) = marker_render_info(&document, &cascade, first).expect("none marker");
    assert_eq!(content, "");
    let before = scene.commands.len();
    paint_list_marker(
        &mut scene, &document, &cascade, first, 0.0, 0.0, 200.0, 30.0, 0.0,
    );
    assert_eq!(scene.commands.len(), before);
    let (document, cascade, first, _) = list_fixture(
        "display: list-item; font-size: 0",
        "display: list-item",
        None,
    );
    paint_list_marker(
        &mut scene, &document, &cascade, first, 0.0, 0.0, 200.0, 30.0, 0.0,
    );
    paint_list_marker(
        &mut scene, &document, &cascade, first, 0.0, 0.0, 0.0, 30.0, 0.0,
    );
    let (document, cascade, first, _) = list_fixture(
        "display: list-item",
        "display: list-item",
        Some(r##"li::marker { content: "\u{200b}" }"##),
    );
    paint_list_marker(
        &mut scene, &document, &cascade, first, 0.0, 0.0, 200.0, 30.0, 0.0,
    );
}

#[test]
fn border_radius_normalization_scales_adjacent_edges() {
    assert_eq!(
        *used_border_radii(
            &ComputedBorderRadius::all(ComputedLength(80.0)),
            100.0,
            100.0
        ),
        [[50.0, 50.0]; 4]
    );
}

#[test]
fn elliptical_background_paths_keep_both_axes_and_independent_insets() {
    let radius = ComputedBorderRadius::elliptical(
        [ComputedLengthPercentage::Px(30.0); 4],
        [ComputedLengthPercentage::Px(15.0); 4],
    );
    let path = rounded_background_path(
        0.0,
        0.0,
        100.0,
        50.0,
        &radius,
        (0.0, 0.0, 0.0, 0.0),
        (100.0, 50.0),
    )
    .unwrap();
    assert_eq!(
        path.elements()[0],
        kurbo::PathEl::MoveTo(Point::new(0.0, 15.0))
    );
    let inset = rounded_background_path(
        4.0,
        2.0,
        94.0,
        47.0,
        &radius,
        (4.0, 2.0, 6.0, 3.0),
        (100.0, 50.0),
    )
    .unwrap();
    assert_eq!(
        inset.elements()[0],
        kurbo::PathEl::MoveTo(Point::new(4.0, 15.0))
    );
    assert_eq!(
        kurbo::Shape::bounding_box(&inset),
        Rect::new(4.0, 2.0, 94.0, 47.0)
    );
}

#[test]
fn elliptical_background_raster_distinguishes_the_vertical_axis() {
    let radius = ComputedBorderRadius::elliptical(
        [ComputedLengthPercentage::Px(30.0); 4],
        [ComputedLengthPercentage::Px(15.0); 4],
    );
    let mut scene = Scene::new();
    fill_rounded_background(
        &mut scene,
        Color::from_rgba8(255, 0, 0, 255),
        0.0,
        0.0,
        100.0,
        50.0,
        &radius,
        (0.0, 0.0, 0.0, 0.0),
        (100.0, 50.0),
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        50,
    );
    assert_eq!(
        &rgba[(8 * 100 + 8) * 4..(8 * 100 + 8) * 4 + 4],
        &[255, 0, 0, 255]
    );
    assert_eq!(rgba[(2 * 100 + 8) * 4 + 3], 0);
}

#[test]
fn border_radius_paint_keeps_both_axes_and_percentages() {
    let radius = ComputedBorderRadius::elliptical(
        [ComputedLengthPercentage::Px(12.0); 4],
        [ComputedLengthPercentage::Percent(25.0); 4],
    );
    assert_eq!(paintable_border_radius(&radius, true), radius);
    assert_eq!(
        paintable_border_radius(&radius, false).used(100.0, 50.0),
        [[0.0, 0.0]; 4]
    );
}

#[test]
fn background_image_geometry_covers_supported_size_and_position_forms() {
    let decoded = raikiri_traits::DecodedImage::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
    // Construct the non-exhaustive computed position values through the
    // real parser/cascade boundary rather than bypassing their visibility
    // contract with struct literals.
    let mut document = Document::new();
    let start_px_id = document.append_element(
        Some(document.root_index()),
        "div",
        Some("display:block;background-position: 3px 4px"),
    );
    let start_percent_id = document.append_element(
        Some(document.root_index()),
        "div",
        Some("display:block;background-position: 25% 50%"),
    );
    let end_px_id = document.append_element(
        Some(document.root_index()),
        "div",
        Some("display:block;background-position: right 3px bottom 4px"),
    );
    let end_percent_id = document.append_element(
        Some(document.root_index()),
        "div",
        Some("display:block;background-position: bottom 50% right 25%"),
    );
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let repeat = cascade.computed[start_px_id].background_layers()[0].repeat;
    let start_px = cascade.computed[start_px_id].background_layers()[0].position;
    let start_percent = cascade.computed[start_percent_id].background_layers()[0].position;
    let end_px = cascade.computed[end_px_id].background_layers()[0].position;
    let end_percent = cascade.computed[end_percent_id].background_layers()[0].position;
    let mut scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        100.0,
        50.0,
        &start_px,
        &repeat,
        None,
    );
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        100.0,
        50.0,
        &start_percent,
        &repeat,
        None,
    );
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        20.0,
        10.0,
        &end_px,
        &repeat,
        None,
    );
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        50.0,
        12.5,
        &end_percent,
        &repeat,
        None,
    );
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        12.0,
        6.0,
        &start_px,
        &repeat,
        None,
    );
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        22.0,
        11.0,
        &start_px,
        &repeat,
        None,
    );
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        2.0,
        1.0,
        &start_px,
        &repeat,
        None,
    );
    assert!(!scene.commands.is_empty());

    let before = scene.commands.len();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 0.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 0.0, 50.0),
        100.0,
        50.0,
        &start_px,
        &repeat,
        None,
    );
    let zero = raikiri_traits::DecodedImage::new(0, 1, Vec::new());
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(zero.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        100.0,
        50.0,
        &start_px,
        &repeat,
        None,
    );
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        -1.0,
        10.0,
        &start_px,
        &repeat,
        None,
    );
    assert_eq!(scene.commands.len(), before);
}

#[test]
fn background_image_dimensions_resolve_size_against_intrinsic_metadata() {
    let intrinsic = raikiri_traits::ImageIntrinsicSize::new(Some(2.0), Some(1.0), Some(2.0));

    assert_eq!(
        background_image_dimensions(&ComputedBackgroundSize::Cover, 100.0, 50.0, intrinsic),
        Some((100.0, 50.0))
    );
    assert_eq!(
        background_image_dimensions(&ComputedBackgroundSize::Contain, 100.0, 50.0, intrinsic),
        Some((100.0, 50.0))
    );
    assert_eq!(
        background_image_dimensions(
            &ComputedBackgroundSize::Explicit {
                width: ComputedLengthPercentageOrAuto::Px(20.0),
                height: ComputedLengthPercentageOrAuto::Px(10.0),
            },
            100.0,
            50.0,
            intrinsic,
        ),
        Some((20.0, 10.0))
    );
    assert_eq!(
        background_image_dimensions(
            &ComputedBackgroundSize::Explicit {
                width: ComputedLengthPercentageOrAuto::Percent(50.0),
                height: ComputedLengthPercentageOrAuto::Percent(25.0),
            },
            100.0,
            50.0,
            intrinsic,
        ),
        Some((50.0, 12.5))
    );
    assert_eq!(
        background_image_dimensions(
            &ComputedBackgroundSize::Explicit {
                width: ComputedLengthPercentageOrAuto::Calc(
                    raikiri_style::property::CalcLengthPercentage {
                        percent: 10.0,
                        px: 2.0,
                    },
                ),
                height: ComputedLengthPercentageOrAuto::Auto,
            },
            100.0,
            50.0,
            intrinsic,
        ),
        Some((12.0, 6.0))
    );
    assert_eq!(
        background_image_dimensions(
            &ComputedBackgroundSize::Explicit {
                width: ComputedLengthPercentageOrAuto::Auto,
                height: ComputedLengthPercentageOrAuto::Calc(
                    raikiri_style::property::CalcLengthPercentage {
                        percent: 20.0,
                        px: 1.0,
                    },
                ),
            },
            100.0,
            50.0,
            intrinsic,
        ),
        Some((22.0, 11.0))
    );
    assert_eq!(
        background_image_dimensions(
            &ComputedBackgroundSize::Explicit {
                width: ComputedLengthPercentageOrAuto::Auto,
                height: ComputedLengthPercentageOrAuto::Auto,
            },
            100.0,
            50.0,
            intrinsic,
        ),
        Some((2.0, 1.0))
    );
    assert_eq!(
        background_image_dimensions(
            &ComputedBackgroundSize::Explicit {
                width: ComputedLengthPercentageOrAuto::Px(-1.0),
                height: ComputedLengthPercentageOrAuto::Px(10.0),
            },
            100.0,
            50.0,
            intrinsic,
        ),
        None
    );
}

#[test]
fn ratio_only_auto_background_uses_positioning_area_as_default_size() {
    let intrinsic = raikiri_traits::ImageIntrinsicSize::new(None, None, Some(2.0));
    let auto = ComputedBackgroundSize::Explicit {
        width: ComputedLengthPercentageOrAuto::Auto,
        height: ComputedLengthPercentageOrAuto::Auto,
    };

    assert_eq!(
        background_image_dimensions(&auto, 600.0, 400.0, intrinsic),
        Some((600.0, 300.0))
    );
    assert_eq!(
        background_image_dimensions(&ComputedBackgroundSize::Contain, 600.0, 400.0, intrinsic),
        Some((600.0, 300.0))
    );
    assert_eq!(
        background_image_dimensions(&ComputedBackgroundSize::Cover, 600.0, 400.0, intrinsic),
        Some((800.0, 400.0))
    );
}

fn root_border_document(style: &str) -> Document {
    let mut document = Document::new();
    let html = document.append_element(
        Some(0),
        "html",
        Some(format!("display:block;width:100px;height:100px;{style}")),
    );
    document.append_element(Some(html), "body", Some("display:none"));
    document
}

#[allow(clippy::too_many_arguments)]
fn paint_laid_out_document_decorations(
    image_cache: &ImageBrushCache,
    scene: &mut impl PaintScene,
    document: &mut Document,
    cascade: &CascadeResult,
    page: PageBox,
    pixels: Option<&dyn ImagePixelSource>,
    warnings: &mut Vec<RenderWarning>,
) {
    if document.document_element_index().is_none() {
        return;
    }
    raikiri_dom::layout_single_page(document, cascade, page).expect("layout");
    let snapshots = document
        .shared_compact_counter_snapshots(cascade)
        .expect("counters");
    paint_document_impl(
        image_cache,
        scene,
        document,
        cascade,
        &snapshots,
        page,
        0.0,
        None,
        page.width,
        pixels,
        warnings,
        &[],
        Affine::IDENTITY,
        None,
    );
}

#[test]
fn painting_document_decorations_without_a_root_is_noop() {
    let mut document = Document::new();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let mut scene = Scene::new();
    paint_laid_out_document_decorations(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &mut document,
        &cascade,
        PageBox::A4,
        None,
        &mut Vec::new(),
    );
    assert!(scene.commands.is_empty());
}

#[test]
fn painting_document_decorations_paints_html_border_sides() {
    let mut document = root_border_document("border:5px solid red");
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let mut scene = Scene::new();
    paint_laid_out_document_decorations(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &mut document,
        &cascade,
        PageBox::A4,
        None,
        &mut Vec::new(),
    );
    let fills = scene
        .commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::Fill(_)))
        .count();
    assert_eq!(fills, 4, "one fill strip per border side");
}

fn canvas_fixture(page_css: Option<&str>, body_style: Option<&str>) -> (Document, CascadeResult) {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let head = document.append_element(Some(html), "head", None::<&str>);
    if let Some(css) = page_css {
        let style = document.append_element(Some(head), "style", None::<&str>);
        document.append_text(style, css);
    }
    let body = document.append_element(Some(html), "body", body_style);
    document.append_text(body, "hi");
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    (document, cascade)
}

/// Lay out and paint the margin boxes of a single-page document, as the
/// page painter does for its first page.
fn paint_margin_boxes_of_first_page(
    scene: &mut Scene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    warnings: &mut Vec<RenderWarning>,
) {
    let margin_boxes =
        layout_page_margin_boxes(document, cascade, page_box, 0, 1, false, None, None);
    paint_page_margin_boxes(
        &crate::walk::ImageBrushCache::default(),
        scene,
        &margin_boxes,
        page_box,
        None,
        warnings,
    );
}

/// Paint the page background and the canvas background of one page, which
/// the page painter separates by the margin boxes behind the canvas.
fn paint_page_and_canvas_background(
    scene: &mut Scene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    warnings: &mut Vec<RenderWarning>,
) {
    paint_page_background(
        &crate::walk::ImageBrushCache::default(),
        scene,
        document,
        cascade,
        page_box,
        None,
        warnings,
    );
    paint_canvas_background(
        &crate::walk::ImageBrushCache::default(),
        scene,
        document,
        cascade,
        page_box,
        None,
        None,
        warnings,
    );
}

fn fill_count(document: &Document, cascade: &CascadeResult) -> usize {
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_page_and_canvas_background(&mut scene, document, cascade, PageBox::A4, &mut warnings);
    assert!(warnings.is_empty());
    scene
        .commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::Fill(_)))
        .count()
}

#[test]
fn canvas_background_paints_body_color_over_white_page() {
    let (document, cascade) = canvas_fixture(None, Some("background-color: blue"));
    assert!(raikiri_dom::page_margins(&cascade, PageBox::A4).is_zero());
    assert_eq!(fill_count(&document, &cascade), 2);
}

#[test]
fn canvas_background_without_body_color_paints_page_only() {
    let (document, cascade) = canvas_fixture(None, None);
    assert_eq!(fill_count(&document, &cascade), 1);
}

#[test]
fn canvas_background_ignores_a_frameset_background() {
    // Only a `body` propagates its background to the canvas.
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    document.append_element(Some(html), "frameset", Some("background-color: blue"));
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    assert_eq!(fill_count(&document, &cascade), 1);
}

#[test]
fn canvas_background_with_page_margins_keeps_canvas_layer() {
    let (document, cascade) = canvas_fixture(
        Some("@page { margin: 5px; }"),
        Some("background-color: blue"),
    );
    assert!(!raikiri_dom::page_margins(&cascade, PageBox::A4).is_zero());
    assert_eq!(fill_count(&document, &cascade), 2);
}

#[test]
fn a_page_outline_takes_the_color_of_a_modern_syntax_page_color() {
    // `color()` is a modern syntax, so the page `color` is kept as a modern
    // color declaration, and the outline still paints it for `currentcolor`.
    let (mut document, cascade) = canvas_fixture(
        Some("@page { margin: 20px; color: color(srgb 1 0 0); outline: 4px solid currentcolor; }"),
        None,
    );
    raikiri_dom::layout_single_page(&mut document, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &document, &cascade, PageBox::A4).expect("paint succeeds");
    let red = Color::from_rgba8(255, 0, 0, 255);
    let red_fills = scene
        .commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::Fill(fill) if fill.brush == red.into()))
        .count();
    assert_eq!(red_fills, 4, "one fill for each side of the outline");
}

#[test]
fn a_root_with_display_none_paints_blank_paper() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:none"));
    let head = document.append_element(Some(html), "head", None::<&str>);
    let style = document.append_element(Some(head), "style", None::<&str>);
    document.append_text(
        style,
        "@page { margin: 20px; background: red; border: 2px solid red; \
         @top-center { content: 'x'; background: red; } }",
    );
    let body = document.append_element(Some(html), "body", Some("background:blue"));
    document.append_text(body, "hi");
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).unwrap();
    raikiri_dom::layout_single_page(&mut document, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &document, &cascade, PageBox::A4).expect("paint succeeds");

    assert_eq!(scene.commands.len(), 1, "only the paper is painted");
    let RenderCommand::Fill(fill) = &scene.commands[0] else {
        panic!("expected a fill, got {:?}", scene.commands[0]);
    };
    assert_eq!(fill.brush, Color::from_rgba8(255, 255, 255, 255).into());

    struct NoImages;
    impl raikiri_traits::ImagePixelSource for NoImages {
        fn get_decoded(
            &self,
            _url: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            None
        }
    }
    let mut scene = Scene::new();
    let warnings = crate::paint_single_page_with_images_and_warnings(
        &mut scene,
        &document,
        &cascade,
        PageBox::A4,
        &NoImages,
    )
    .expect("paint succeeds");
    assert!(warnings.is_empty());
    assert_eq!(scene.commands.len(), 1, "only the paper is painted");

    let events = crate::trace_paint_order(&document, &cascade, PageBox::A4, 0.0, None)
        .expect("trace succeeds");
    assert!(events.is_empty(), "the trace walks no boxes: {events:?}");
}

fn transformed_box_scene(transform: &str, origin: &str) -> Scene {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let body = document.append_element(Some(html), "body", Some("margin:0"));
    document.append_element(Some(body), "div", Some(format!(
        "display:block;position:absolute;left:10px;top:20px;width:100px;height:50px;background:green;transform:{transform};transform-origin:{origin}"
    )));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).unwrap();
    raikiri_dom::layout_single_page(&mut document, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &document, &cascade, PageBox::A4).expect("paint succeeds");
    scene
}

#[test]
fn css_transforms_move_painted_box_corners_about_the_authored_origin() {
    // Hand-derived points for the border box (10,20)..(110,70).
    // Omitting a matrix function, reversing composition, or ignoring the
    // authored origin changes these painted corner positions.
    for (transform, origin, first, opposite) in [
        ("skew(45deg, 0deg)", "0 0", (10., 20.), (160., 70.)),
        ("skewX(45deg)", "0 0", (10., 20.), (160., 70.)),
        ("skewY(45deg)", "0 0", (10., 20.), (110., 170.)),
        ("scale(2, 3)", "0 0", (10., 20.), (210., 170.)),
        ("scaleX(2)", "0 0", (10., 20.), (210., 70.)),
        ("scaleY(3)", "0 0", (10., 20.), (110., 170.)),
        ("rotate(90deg)", "0 0", (10., 20.), (-40., 120.)),
        ("rotate(90deg)", "50% 50%", (85., -5.), (35., 95.)),
        ("rotate(90deg)", "right bottom", (160., -30.), (110., 70.)),
        ("matrix(1, 0, 1, 1, 5, 7)", "0 0", (15., 27.), (165., 77.)),
        (
            "translate(10px, 5px) scale(2)",
            "0 0",
            (20., 25.),
            (220., 125.),
        ),
        (
            "scale(2) translate(10px, 5px)",
            "0 0",
            (30., 30.),
            (230., 130.),
        ),
        (
            "scale(2) translateX(10%) translateY(20%)",
            "0 0",
            (30., 40.),
            (230., 140.),
        ),
    ] {
        let scene = transformed_box_scene(transform, origin);
        let fill = scene
            .commands
            .iter()
            .filter_map(|command| match command {
                RenderCommand::Fill(fill) => Some(fill),
                _ => None,
            })
            .next_back()
            .unwrap();
        let bbox = kurbo::Shape::bounding_box(&fill.shape);
        for (point, expected) in [
            (bbox.origin(), first),
            (Point::new(bbox.x1, bbox.y1), opposite),
        ] {
            let actual = fill.transform * point;
            assert!(
                (actual.x - expected.0).abs() < 1e-5 && (actual.y - expected.1).abs() < 1e-5,
                "{transform} / {origin}: {actual:?} != {expected:?}"
            );
        }
    }
}

fn transform_markup_scene(markup: &str) -> Scene {
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");
    scene
}

#[test]
fn review_atomic_column_descendants_paint_once_after_the_legal_break() {
    let scene = transform_markup_scene(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='height:30px'></div><div style='height:150px;break-before:avoid'><div style='height:75px;background:red'></div><div style='height:75px;background:green'></div></div></div></body>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 800 + x) * 4..(y * 800 + x) * 4 + 4];
    assert_eq!(pixel(10, 50), &[255, 255, 255, 255]);
    assert_eq!(pixel(60, 10), &[255, 0, 0, 255]);
    assert_eq!(pixel(60, 100), &[0, 128, 0, 255]);
}

#[test]
fn review_column_container_background_and_border_use_its_border_box() {
    let scene = transform_markup_scene(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;box-sizing:border-box;width:120px;height:130px;padding:10px;border:5px solid blue;background:red'><div style='height:20px;break-before:avoid'></div></div></body>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 800 + x) * 4..(y * 800 + x) * 4 + 4];
    assert_eq!(pixel(110, 50), &[255, 0, 0, 255]);
    assert_eq!(pixel(118, 50), &[0, 0, 255, 255]);
    assert_eq!(pixel(125, 50), &[255, 255, 255, 255]);
}

#[test]
fn relative_block_offsets_are_applied_once_to_boxes_and_descendants() {
    for display in [
        "block",
        "flex",
        "grid",
        "inline-block",
        "inline-flex",
        "inline-grid",
    ] {
        for (insets, x, y) in [
            ("left:-10px;top:-10px", 15.0, 25.0),
            ("left:10px;top:12px", 35.0, 47.0),
            ("right:10px;bottom:10px", 15.0, 25.0),
        ] {
            let scene = transform_markup_scene(&format!(
                "<body style='margin:0'><div style='position:absolute;left:10px;top:20px;width:100px;height:80px;padding:10px;border:5px solid red'><div style='display:{display};position:relative;{insets};width:20px;height:20px;background:green'><div style='width:10px;height:10px;background:blue'></div></div></div>",
            ));
            let fills: Vec<_> = scene
                .commands
                .iter()
                .filter_map(|command| match command {
                    RenderCommand::Fill(fill) => Some(fill),
                    _ => None,
                })
                .collect();
            let green = fills[fills.len() - 2];
            let blue = fills[fills.len() - 1];
            for (fill, size) in [(green, 20.0), (blue, 10.0)] {
                let rect = kurbo::Shape::bounding_box(&fill.shape);
                assert_eq!(fill.transform * rect.origin(), Point::new(x, y), "{insets}");
                assert_eq!(
                    fill.transform * Point::new(rect.x1, rect.y1),
                    Point::new(x + size, y + size),
                    "{insets}"
                );
            }
        }
    }
}

#[test]
fn a_manually_placed_table_caption_retains_its_relative_offset() {
    let scene = transform_markup_scene(
        "<body style='margin:0'><table style='width:100px'><caption style='width:100px;height:50px;margin-left:200px;position:relative;left:-200px;background:green'></caption><tr><td></td></tr></table>",
    );
    let fill = scene
        .commands
        .iter()
        .rev()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => Some(fill),
            _ => None,
        })
        .expect("caption background");
    let rect = kurbo::Shape::bounding_box(&fill.shape);
    assert_eq!((fill.transform * rect.origin()).x, 0.0);
}

#[test]
fn manually_placed_roots_floats_and_multicol_children_keep_relative_offsets() {
    for (markup, expected) in [
        (
            "<body style='margin:0;position:relative;left:10px;top:12px'><div style='width:20px;height:20px;background:green'></div>",
            Point::new(10.0, 12.0),
        ),
        (
            "<body style='margin:0'><div style='width:100px;height:80px'><div style='float:left;position:relative;left:10px;top:12px;width:20px;height:20px;background:green'></div></div>",
            Point::new(10.0, 12.0),
        ),
        (
            "<body style='margin:0'><div style='display:flex;width:100px;height:80px'><div style='float:left;position:relative;left:10px;top:12px;width:20px;height:20px;background:green'></div></div>",
            Point::new(10.0, 12.0),
        ),
        (
            "<body style='margin:0'><div style='display:grid;width:100px;height:80px'><div style='float:left;position:relative;left:10px;top:12px;width:20px;height:20px;background:green'></div></div>",
            Point::new(10.0, 12.0),
        ),
        (
            "<body style='margin:0'><div style='width:200px;column-count:2;column-gap:0'><div style='display:grid;position:relative;top:12px;width:20px;height:20px;background:green'></div></div>",
            Point::new(0.0, 12.0),
        ),
        (
            "<body style='margin:0'><div style='column-count:2;width:200px;height:60px'><div style='min-block-size:40px;break-inside:avoid;position:relative;left:10px;top:12px;width:20px;background:green'></div></div>",
            Point::new(10.0, 12.0),
        ),
        // The rounded box cannot be sliced, so the children are spaced apart
        // instead, and only the block offset is left to paint.
        (
            "<body style='margin:0'><div style='column-count:2;width:200px;height:60px'><div style='min-block-size:40px;break-inside:avoid'></div><div style='height:70px;border:2px solid;border-radius:2px'></div><div style='position:relative;left:10px;top:12px;width:20px;height:10px;background:green'></div></div>",
            Point::new(10.0, 172.0),
        ),
        // The columns place these boxes, and paint adds the whole offset.
        (
            "<body style='margin:0'><div style='column-count:2;column-fill:auto;width:200px;height:60px'><div style='height:60px'></div><div style='position:relative;left:10px;top:12px;width:20px;height:10px;background:green'></div></div>",
            Point::new(118.0, 12.0),
        ),
        (
            "<body style='margin:0'><div style='column-count:2;column-fill:auto;width:200px;height:60px'><div style='height:30px'></div><div style='position:relative;left:10px;bottom:-12px;width:20px;height:10px;background:green'></div></div>",
            Point::new(10.0, 42.0),
        ),
    ] {
        let scene = transform_markup_scene(markup);
        let fill = scene
            .commands
            .iter()
            .rev()
            .find_map(|command| match command {
                RenderCommand::Fill(fill) => Some(fill),
                _ => None,
            })
            .expect("child background");
        let rect = kurbo::Shape::bounding_box(&fill.shape);
        assert_eq!(fill.transform * rect.origin(), expected, "{markup}");
    }
}

#[test]
fn painted_relative_offsets_resolve_percentages_against_the_containing_block() {
    // Hand-computed: the containing block's content box is 100px wide. A
    // percentage of its height applies only where that height is definite,
    // and otherwise counts as `auto` (CSS 2.1 §9.3.2), so `bottom` applies.
    for (markup, expected) in [
        (
            "<body style='margin:0'><div style='width:100px;height:200px'><div style='float:left;position:relative;left:10%;top:10%;width:20px;height:20px;background:green'></div></div>",
            Point::new(10.0, 20.0),
        ),
        (
            "<body style='margin:0'><div style='width:100px;height:200px'><div style='float:left;position:relative;left:calc(5% + 5px);top:calc(10% - 8px);width:20px;height:20px;background:green'></div></div>",
            Point::new(10.0, 12.0),
        ),
        (
            "<body style='margin:0'><div style='width:100px'><div style='float:left;position:relative;right:10%;top:10%;bottom:4px;width:20px;height:20px;background:green'></div></div>",
            Point::new(-10.0, -4.0),
        ),
        (
            "<body style='margin:0'><div style='width:200px;column-count:2;column-gap:0;height:100px'><div style='display:grid;position:relative;top:calc(10% + 2px);width:20px;height:20px;background:green'></div></div>",
            Point::new(0.0, 12.0),
        ),
    ] {
        let scene = transform_markup_scene(markup);
        let fill = scene
            .commands
            .iter()
            .rev()
            .find_map(|command| match command {
                RenderCommand::Fill(fill) => Some(fill),
                _ => None,
            })
            .expect("child background");
        let rect = kurbo::Shape::bounding_box(&fill.shape);
        assert_eq!(fill.transform * rect.origin(), expected, "{markup}");
    }
}

#[test]
fn transformed_opacity_group_keeps_its_clip_in_page_coordinates() {
    let scene = transform_markup_scene(
        "<body style='margin:0'><div style='position:absolute;left:900px;top:0;width:100px;height:100px;background:green;opacity:.5;transform:matrix(1,0,0,1,-900,0)'></div>",
    );
    let clip = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::PushLayer(layer) => Some(layer),
            _ => None,
        })
        .unwrap();
    let bounds = kurbo::Shape::bounding_box(&clip.clip);
    assert_eq!(clip.transform * bounds.origin(), Point::new(0.0, 0.0));
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let pixel = &rgba[(10 * 800 + 10) * 4..(10 * 800 + 10) * 4 + 4];
    // The backend quantizes half coverage to bytes; either rounding is valid.
    for (actual, expected) in pixel.iter().zip([128u8, 192, 128, 255]) {
        assert!(actual.abs_diff(expected) <= 1);
    }
}

#[test]
fn non_replaced_inline_ignores_own_transform_and_retains_ancestor_matrix() {
    for display in ["inline", "inline-block"] {
        let scene = transform_markup_scene(&format!(
            "<body style='margin:0'><div style='transform:scale(2);transform-origin:0 0'><span style='display:{display};transform:scale(0)'>TEXT</span></div>"
        ));
        let glyph = scene.commands.iter().find_map(|command| match command {
            RenderCommand::GlyphRun(glyph) => Some(glyph),
            _ => None,
        });
        if display == "inline" {
            let coeffs = glyph
                .expect("non-replaced inline text must remain visible")
                .transform
                .as_coeffs();
            assert_eq!(&coeffs[..4], &[2.0, 0.0, 0.0, 2.0]);
        } else {
            assert!(
                glyph.is_none(),
                "singular inline-block transform hides text"
            );
        }
    }
}

#[test]
fn nested_transforms_cover_descendant_glyphs_and_overflow_without_leaking_to_siblings() {
    let scene = transform_markup_scene(
        "<body style='margin:0'><div style='position:absolute;left:10px;top:20px;width:100px;height:50px;overflow:hidden;transform:scale(2);transform-origin:0 0'><div style='position:absolute;left:5px;top:7px;width:10px;height:8px;background:blue;transform:rotate(90deg);transform-origin:0 0'>TEXT</div></div><div style='position:absolute;left:300px;top:0;width:10px;height:10px;background:red'></div>",
    );
    let fills: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) => Some(fill),
            _ => None,
        })
        .collect();
    let blue = fills[fills.len() - 2];
    let bbox = kurbo::Shape::bounding_box(&blue.shape);
    let first = blue.transform * bbox.origin();
    let opposite = blue.transform * Point::new(bbox.x1, bbox.y1);
    assert!((first.x - 20.0).abs() < 1e-5 && (first.y - 34.0).abs() < 1e-5);
    assert!((opposite.x - 4.0).abs() < 1e-5 && (opposite.y - 54.0).abs() < 1e-5);
    assert_eq!(fills.last().unwrap().transform, Affine::IDENTITY);
    let clip = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::PushClipLayer(clip) => Some(clip),
            _ => None,
        })
        .unwrap();
    assert_eq!(&clip.transform.as_coeffs()[..4], &[2.0, 0.0, 0.0, 2.0]);
    let glyph = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::GlyphRun(glyph) => Some(glyph),
            _ => None,
        })
        .unwrap();
    let coeffs = glyph.transform.as_coeffs();
    for (actual, expected) in coeffs[..4].iter().zip([0.0, 2.0, -2.0, 0.0]) {
        assert!((actual - expected).abs() < 1e-5);
    }
}

#[test]
fn transformed_text_and_image_fallback_keep_page_content_clips_untransformed() {
    let scene = transform_markup_scene(
        "<style>@page { margin-left:200px; margin-right:200px }</style><body style='margin:0'><div style='width:100px;height:50px;background:green;transform:scale(2);transform-origin:0 0'>TEXT<img style='display:block;width:10px;height:10px;overflow:visible' src='green-100.png'></div>",
    );
    // The image is not clipped (`overflow: visible`), so every clip layer is a
    // page content clip.
    let clips: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::PushClipLayer(clip) => Some(clip),
            _ => None,
        })
        .collect();
    assert!(
        clips.len() >= 3,
        "background, glyph and fallback page clips must be exercised"
    );
    for clip in clips {
        assert_eq!(clip.transform, Affine::IDENTITY);
    }
    assert!(
        scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::GlyphRun(_)))
    );
}

#[test]
fn image_fallback_paints_inside_the_content_clip() {
    let scene = transform_markup_scene(
        "<body style='margin:0'><img style='display:block;width:20px;height:20px;padding:5px' src='green-100.png'>",
    );
    let start = scene
        .commands
        .iter()
        .position(|command| match command {
            RenderCommand::PushClipLayer(clip) => {
                kurbo::Shape::bounding_box(&clip.clip) == kurbo::Rect::new(5.0, 5.0, 25.0, 25.0)
            }
            _ => false,
        })
        .expect("the image clips at its content box");
    let mut depth = 0usize;
    let mut fills = 0;
    for command in &scene.commands[start..] {
        match command {
            RenderCommand::PushClipLayer(_) | RenderCommand::PushLayer(_) => depth += 1,
            RenderCommand::PopLayer => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            RenderCommand::Fill(_) => fills += 1,
            _ => {}
        }
    }
    assert!(fills > 0, "the fallback colour paints inside the clip");
}

#[test]
fn flowed_text_page_clip_includes_page_padding() {
    let scene = transform_markup_scene(
        "<style>@page { margin:10px 200px; padding:20px 30px }</style><body style='margin:0'>TEXT</body>",
    );
    let page_width = PageBox::A4.width as f64;
    let page_height = PageBox::A4.height as f64;
    let glyph_index = scene
        .commands
        .iter()
        .position(|command| matches!(command, RenderCommand::GlyphRun(_)))
        .expect("the text paints");
    let clip = scene.commands[..glyph_index]
        .iter()
        .rev()
        .find_map(|command| match command {
            RenderCommand::PushClipLayer(clip) => Some(kurbo::Shape::bounding_box(&clip.clip)),
            _ => None,
        })
        .expect("flowed text is clipped to the page");
    // The clip ends at the page border box's right edge, past the 30px
    // right page padding, so ink overflowing into that padding shows.
    // Along y, the paging axis, it keeps to the page content box.
    assert!((clip.x1 - (page_width - 200.0)).abs() < 0.01, "{clip:?}");
    assert!((clip.y0 - 30.0).abs() < 0.01, "{clip:?}");
    assert!((clip.y1 - (page_height - 30.0)).abs() < 0.01, "{clip:?}");
}

#[test]
fn vertical_root_text_page_clip_keeps_right_page_padding_clipped() {
    let scene = transform_markup_scene(
        "<style>@page { margin:10px 200px; padding:20px 30px }</style><html style='writing-mode:vertical-lr'><body style='margin:0'>TEXT</body></html>",
    );
    let page_width = PageBox::A4.width as f64;
    let glyph_index = scene
        .commands
        .iter()
        .position(|command| matches!(command, RenderCommand::GlyphRun(_)))
        .expect("the text paints");
    let clip = scene.commands[..glyph_index]
        .iter()
        .rev()
        .find_map(|command| match command {
            RenderCommand::PushClipLayer(clip) => Some(kurbo::Shape::bounding_box(&clip.clip)),
            _ => None,
        })
        .expect("flowed text is clipped to the page");
    // x is the paging axis here, so the right page padding stays clipped.
    assert!((clip.x1 - (page_width - 230.0)).abs() < 0.01, "{clip:?}");
}

#[test]
fn replaced_inline_image_composes_own_and_ancestor_transform() {
    struct Pixels;
    impl ImagePixelSource for Pixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                4,
                4,
                [0u8, 128, 0, 255].repeat(16),
            )))
        }
    }
    let mut parsed = raikiri_html::parse("<body style='margin:0'><div style='transform:scale(2);transform-origin:0 0'><img src='https://example.test/green.png' style='width:10px;height:10px;transform:scale(3);transform-origin:0 0'></div>".as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    let warnings = crate::paint_single_page_with_images_and_warnings(
        &mut scene,
        &parsed.dom,
        &cascade,
        PageBox::A4,
        &Pixels,
    )
    .expect("test paint stays within the counter snapshot budget");
    assert!(warnings.is_empty());
    let image = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) if matches!(fill.brush, anyrender::Paint::Image(_)) => {
                Some(fill)
            }
            _ => None,
        })
        .unwrap();
    // 4 source pixels map to 10 CSS pixels, then scale by 3 and 2.
    assert_eq!(&image.transform.as_coeffs()[..4], &[15.0, 0.0, 0.0, 15.0]);
}

/// A pixel source that reports a natural size for every URL but hands out
/// `at_size` as the pixels for a concrete paint size.
struct SizedPixels {
    at_size: Option<std::sync::Arc<raikiri_traits::DecodedImage>>,
}

impl ImagePixelSource for SizedPixels {
    fn get_decoded(&self, _: &url::Url) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
        None
    }

    fn intrinsic_size(&self, _: &url::Url) -> Option<raikiri_traits::ImageIntrinsicSize> {
        Some(raikiri_traits::ImageIntrinsicSize::new(
            Some(10.0),
            Some(10.0),
            Some(1.0),
        ))
    }

    fn get_decoded_at_size(
        &self,
        _: &url::Url,
        _: ImageRasterSize,
        _: Option<u64>,
    ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
        self.at_size.clone()
    }
}

/// The warning details painting `markup` reports against `pixels`.
fn image_warning_details(markup: &str, pixels: &SizedPixels) -> Vec<String> {
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page_with_images_and_warnings(
        &mut scene,
        &parsed.dom,
        &cascade,
        PageBox::A4,
        pixels,
    )
    .expect("paint succeeds")
    .into_iter()
    .map(|warning| warning.details)
    .collect()
}

#[test]
fn an_image_without_pixels_at_its_object_size_warns() {
    let details = image_warning_details(
        "<body style='margin:0'><img src='https://example.test/a.png' style='width:10px;height:10px'>",
        &SizedPixels { at_size: None },
    );
    assert_eq!(
        details,
        ["image pixels were unavailable at the requested object size"]
    );
}

#[test]
fn an_image_with_an_empty_raster_warns() {
    let empty = std::sync::Arc::new(raikiri_traits::DecodedImage::new(0, 0, Vec::new()));
    let details = image_warning_details(
        "<body style='margin:0'><img src='https://example.test/a.png' style='width:10px;height:10px'>",
        &SizedPixels {
            at_size: Some(empty),
        },
    );
    assert_eq!(details, ["image pixels had an empty raster size"]);
}

#[test]
fn a_background_image_without_pixels_warns() {
    let details = image_warning_details(
        "<body style='margin:0;width:20px;height:20px;background:url(https://example.test/a.png)'>",
        &SizedPixels { at_size: None },
    );
    assert_eq!(
        details,
        ["CSS background image could not be rasterized; the image was skipped"]
    );
}

#[test]
fn quarter_turn_preserves_axis_aligned_pixel_edges() {
    let scene = transform_markup_scene(
        "<!DOCTYPE html><style>body {margin:0} div {width:100px;height:100px;background:green;transform:rotate(90deg);transform-origin:50px 50px}</style><div></div>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    for y in 0..100 {
        for x in 0..100 {
            let index = (y * 800 + x) * 4;
            assert_eq!(&rgba[index..index + 4], &[0, 128, 0, 255]);
        }
    }
}

#[test]
fn quarter_turn_uses_the_painted_border_box_at_fractional_layout_origin() {
    let raster = |markup| {
        let scene = transform_markup_scene(markup);
        anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |renderer| renderer.append_scene(scene, Affine::IDENTITY),
            800,
            600,
        )
    };
    let actual = raster(
        "<!DOCTYPE html><style>body {margin:0} #outer {position:absolute;top:50.2px;left:0;width:100px;height:100px;background:red} #inner {width:100px;height:100px;background:green;transform:rotate(90deg);transform-origin:50px 50px}</style><div id='outer'><div id='inner'></div></div>",
    );
    let expected = raster(
        "<!DOCTYPE html><style>body {margin:0} div {position:absolute;top:50.2px;left:0;width:100px;height:100px;background:green}</style><div></div>",
    );
    assert!(actual == expected);
}

#[test]
fn fractional_transform_origins_and_percentage_translation_share_painted_bounds() {
    for (origin, expected) in [
        ("0 0", (0.0, 0.0)),
        ("50% 50%", (-50.5, -5.5)),
        ("right bottom", (-101.0, -11.0)),
    ] {
        let mut document = Document::new();
        document.append_element(
            Some(0),
            "div",
            Some(format!("transform:scale(2);transform-origin:{origin}")),
        );
        let rules = build_rule_tree(&document);
        let cascade = cascade(&document, &rules).unwrap();
        let matrix = element_transform(
            &cascade.computed[1],
            0.4,
            0.4,
            100.2,
            10.4,
            PaintInsets::new(0.0, 0.0, 0.0, 0.0),
            Affine::IDENTITY,
        );
        let actual = matrix * Point::new(0.0, 0.0);
        assert_eq!(actual, Point::new(expected.0, expected.1));
    }
    let mut document = Document::new();
    document.append_element(
        Some(0),
        "div",
        Some("display:block;transform:scale(1) translate(100%,100%);transform-origin:0 0"),
    );
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).unwrap();
    let actual = element_transform(
        &cascade.computed[1],
        0.4,
        0.4,
        100.2,
        10.4,
        PaintInsets::new(0.0, 0.0, 0.0, 0.0),
        Affine::IDENTITY,
    ) * Point::new(0.0, 0.0);
    assert_eq!(actual, Point::new(101.0, 11.0));

    // A mixed calc resolves its percentage against the same paint box.
    let mut document = Document::new();
    document.append_element(
        Some(0),
        "div",
        Some(
            "display:block;font-size:10px;\
             transform:translate(calc(50% + 1em), calc(-100% - 2px));transform-origin:0 0",
        ),
    );
    let rules = build_rule_tree(&document);
    let computed = raikiri_style::cascade(&document, &rules).unwrap().computed;
    let actual = element_transform(
        &computed[1],
        0.4,
        0.4,
        100.2,
        10.4,
        PaintInsets::new(0.0, 0.0, 0.0, 0.0),
        Affine::IDENTITY,
    ) * Point::new(0.0, 0.0);
    assert_eq!(actual, Point::new(60.5, -13.0));
}

fn background_repeat_fixture(
    repeat: &str,
    position: &str,
) -> (
    ComputedCssPosition,
    raikiri_style::property::BackgroundRepeat,
) {
    let mut document = Document::new();
    let id = document.append_element(
        Some(document.root_index()),
        "div",
        Some(format!(
            "background-repeat:{repeat};background-position:{position}"
        )),
    );
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    (
        cascade.computed[id].background_layers()[0].position,
        cascade.computed[id].background_layers()[0].repeat,
    )
}

/// Origins of the image tiles the recorded background fills cover. A fill that
/// carries its own origin (a `space` or `no-repeat` tile) reports it. A pattern
/// fill repeats the tile along each axis whose sampler repeats, and reports
/// every origin whose tile reaches into the filled shape.
fn background_fill_origins(scene: &Scene) -> Vec<(f64, f64)> {
    let mut origins = Vec::new();
    for command in &scene.commands {
        let RenderCommand::Fill(fill) = command else {
            continue;
        };
        let (anyrender::Paint::Image(brush), Some(brush_transform)) =
            (&fill.brush, fill.brush_transform)
        else {
            let coeffs = fill.transform.as_coeffs();
            origins.push((coeffs[4], coeffs[5]));
            continue;
        };
        let coeffs = brush_transform.as_coeffs();
        let bounds = kurbo::Shape::bounding_box(&fill.shape);
        // Origins along one axis: the first tile, then the repeats on either
        // side of it that still reach into `low..high`.
        let along = |origin: f64, size: f64, low: f64, high: f64, repeats: bool| {
            if !repeats {
                return vec![origin];
            }
            let first = ((low - origin) / size).floor() as i64;
            let last = ((high - origin) / size).ceil() as i64;
            (first..last)
                .map(|index| origin + index as f64 * size)
                .filter(|start| start + size > low && *start < high)
                .collect::<Vec<_>>()
        };
        let xs = along(
            coeffs[4],
            coeffs[0] * brush.image.width as f64,
            bounds.x0,
            bounds.x1,
            brush.sampler.x_extend == peniko::Extend::Repeat,
        );
        let ys = along(
            coeffs[5],
            coeffs[3] * brush.image.height as f64,
            bounds.y0,
            bounds.y1,
            brush.sampler.y_extend == peniko::Extend::Repeat,
        );
        for y in &ys {
            for x in &xs {
                origins.push((*x, *y));
            }
        }
    }
    origins
}

fn background_fill_count(scene: &Scene) -> usize {
    scene
        .commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::Fill(_)))
        .count()
}

#[test]
fn background_repeat_tiles_cover_area_with_clipping() {
    let decoded = raikiri_traits::DecodedImage::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
    let (position, repeat) = background_repeat_fixture("repeat", "0px 0px");
    let mut scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        20.0,
        10.0,
        &position,
        &repeat,
        None,
    );
    // 100 / 20 by 50 / 10 tiles, edge tiles fit exactly here, painted as one
    // repeating pattern.
    assert_eq!(background_fill_count(&scene), 1);
    assert_eq!(background_fill_origins(&scene).len(), 25);
    let origins = background_fill_origins(&scene);
    assert!(origins.contains(&(0.0, 0.0)));
    assert!(origins.contains(&(80.0, 40.0)));
    // The painting area clip keeps partial edge tiles inside the area.
    let clip = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::PushClipLayer(clip) => Some(clip),
            _ => None,
        })
        .expect("repeat paint must clip to the painting area");
    assert_eq!(clip.transform, Affine::IDENTITY);
    let bounds = kurbo::Shape::bounding_box(&clip.clip);
    assert_eq!(bounds, kurbo::Rect::new(0.0, 0.0, 100.0, 50.0));

    // A partial edge tile still counts: 25px wide area with 20px tiles
    // needs an origin at 20px clipped to 25px.
    let mut clipped = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut clipped,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 25.0, 12.0),
        kurbo::Rect::new(0.0, 0.0, 25.0, 12.0),
        20.0,
        10.0,
        &position,
        &repeat,
        None,
    );
    assert_eq!(background_fill_origins(&clipped).len(), 4);
    let origins = background_fill_origins(&clipped);
    assert!(origins.contains(&(20.0, 10.0)));
}

#[test]
fn background_no_repeat_paints_single_origin_tile() {
    let decoded = raikiri_traits::DecodedImage::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
    let (position, repeat) = background_repeat_fixture("no-repeat", "0px 0px");
    let mut scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        20.0,
        10.0,
        &position,
        &repeat,
        None,
    );
    assert_eq!(background_fill_count(&scene), 1);
    assert_eq!(background_fill_origins(&scene), vec![(0.0, 0.0)]);

    // The single tile follows background-position.
    let (offset_position, offset_repeat) = background_repeat_fixture("no-repeat", "3px 4px");
    let mut offset = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut offset,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        20.0,
        10.0,
        &offset_position,
        &offset_repeat,
        None,
    );
    assert_eq!(background_fill_count(&offset), 1);
    assert_eq!(background_fill_origins(&offset), vec![(3.0, 4.0)]);
}

#[test]
fn background_repeat_x_and_y_tile_single_axis() {
    let decoded = raikiri_traits::DecodedImage::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
    let (repeat_x_position, repeat_x) = background_repeat_fixture("repeat-x", "0px 0px");
    let mut scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        20.0,
        10.0,
        &repeat_x_position,
        &repeat_x,
        None,
    );
    // One fill repeats the tile along the row.
    assert_eq!(background_fill_count(&scene), 1);
    assert_eq!(background_fill_origins(&scene).len(), 5);
    for (_, y) in background_fill_origins(&scene) {
        assert_eq!(y, 0.0);
    }

    let (repeat_y_position, repeat_y) = background_repeat_fixture("repeat-y", "0px 0px");
    let mut scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        20.0,
        10.0,
        &repeat_y_position,
        &repeat_y,
        None,
    );
    assert_eq!(background_fill_count(&scene), 1);
    assert_eq!(background_fill_origins(&scene).len(), 5);
    for (x, _) in background_fill_origins(&scene) {
        assert_eq!(x, 0.0);
    }
}

#[test]
fn background_repeat_with_offset_covers_both_directions() {
    let decoded = raikiri_traits::DecodedImage::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
    // Origin at 90px/40px: tiling must extend left and up to cover the area,
    // not only right and down from the origin.
    let (position, repeat) = background_repeat_fixture("repeat", "90px 40px");
    let mut scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        20.0,
        10.0,
        &position,
        &repeat,
        None,
    );
    let origins = background_fill_origins(&scene);
    assert_eq!(origins.len(), 30);
    assert!(origins.contains(&(-10.0, 0.0)));
    assert!(origins.contains(&(90.0, 40.0)));
}

#[test]
fn background_space_tiles_without_clipping_and_spaces_gaps() {
    let decoded = raikiri_traits::DecodedImage::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
    // Exact fit stays 5 by 5 like `repeat` here.
    let (position, repeat) = background_repeat_fixture("space", "0px 0px");
    let mut scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        20.0,
        10.0,
        &position,
        &repeat,
        None,
    );
    assert_eq!(background_fill_count(&scene), 25);
    let origins = background_fill_origins(&scene);
    assert!(origins.contains(&(0.0, 0.0)));
    assert!(origins.contains(&(80.0, 40.0)));

    // 106px positioning with 32px tiles fits 3 per axis with 5px gaps:
    // 0, 37, 74 pinned to both edges without clipping or scaling.
    let mut spaced = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut spaced,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 106.0, 106.0),
        kurbo::Rect::new(0.0, 0.0, 106.0, 106.0),
        32.0,
        32.0,
        &position,
        &repeat,
        None,
    );
    assert_eq!(background_fill_count(&spaced), 9);
    let origins = background_fill_origins(&spaced);
    assert!(origins.contains(&(0.0, 0.0)));
    assert!(origins.contains(&(37.0, 37.0)));
    assert!(origins.contains(&(74.0, 74.0)));

    // A single fitting tile follows `background-position`.
    let (single_position, single_repeat) = background_repeat_fixture("space", "3px 4px");
    let mut single = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut single,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 25.0, 12.0),
        kurbo::Rect::new(0.0, 0.0, 25.0, 12.0),
        20.0,
        10.0,
        &single_position,
        &single_repeat,
        None,
    );
    assert_eq!(background_fill_count(&single), 1);
    assert_eq!(background_fill_origins(&single), vec![(3.0, 4.0)]);
}

#[test]
fn background_round_rescales_to_whole_tiles() {
    let decoded = raikiri_traits::DecodedImage::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
    let (position, repeat) = background_repeat_fixture("round", "0px 0px");
    // Exact fit keeps the base size.
    let mut exact = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut exact,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        20.0,
        10.0,
        &position,
        &repeat,
        None,
    );
    assert_eq!(background_fill_origins(&exact).len(), 25);

    // 100px positioning with 30px tiles rounds to 3 tiles of 33.333px.
    let mut rescaled = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut rescaled,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 30.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 30.0),
        30.0,
        30.0,
        &position,
        &repeat,
        None,
    );
    let origins = background_fill_origins(&rescaled);
    assert_eq!(origins.len(), 3);
    assert!((origins[1].0 - 100.0 / 3.0).abs() < 0.001);

    // Mixed axes combine independently (exact fit gives 5 by 5 for both).
    for (style, expected) in [("space round", 25), ("round space", 25)] {
        let (mixed_position, mixed) = background_repeat_fixture(style, "0px 0px");
        let mut mixed_scene = Scene::new();
        paint_background_image(
            &crate::walk::ImageBrushCache::default(),
            &mut mixed_scene,
            &std::sync::Arc::new(decoded.clone()),
            kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
            kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
            20.0,
            10.0,
            &mixed_position,
            &mixed,
            None,
        );
        assert_eq!(
            background_fill_origins(&mixed_scene).len(),
            expected,
            "{style} must tile both axes"
        );
    }
}

#[test]
fn background_repeat_rejects_nonfinite_tile_geometry() {
    let decoded = raikiri_traits::DecodedImage::new(1, 1, vec![255, 0, 0, 255]);
    let (position, repeat) = background_repeat_fixture("repeat", "0px 0px");
    for (image_w, image_h) in [
        (f64::INFINITY, 10.0),
        (20.0, f64::INFINITY),
        (f64::NAN, 10.0),
        (20.0, f64::NAN),
    ] {
        let mut scene = Scene::new();
        paint_background_image(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            &std::sync::Arc::new(decoded.clone()),
            kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
            kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
            image_w,
            image_h,
            &position,
            &repeat,
            None,
        );
        assert_eq!(background_fill_count(&scene), 0);
    }
    // A non-finite painting area cannot place the origin tile.
    let mut scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(f64::INFINITY, 0.0, f64::INFINITY, 50.0),
        kurbo::Rect::new(f64::INFINITY, 0.0, f64::INFINITY, 50.0),
        20.0,
        10.0,
        &position,
        &repeat,
        None,
    );
    assert_eq!(background_fill_count(&scene), 0);
}

#[test]
fn background_repeat_tiles_paint_contiguous_pixels() {
    let decoded = raikiri_traits::DecodedImage::new(1, 1, vec![255, 0, 0, 255]);
    let (repeat_position, repeat) = background_repeat_fixture("repeat", "0px 0px");
    let mut repeat_scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut repeat_scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 4.0, 4.0),
        kurbo::Rect::new(0.0, 0.0, 4.0, 4.0),
        2.0,
        2.0,
        &repeat_position,
        &repeat,
        None,
    );
    let repeat_rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(repeat_scene, Affine::IDENTITY),
        4,
        4,
    );
    // All four 2px tiles are solid red, including the tile straddling the
    // center and the partial edge coverage.
    for chunk in repeat_rgba.chunks_exact(4) {
        assert_eq!(chunk, &[255, 0, 0, 255]);
    }

    let (single_position, single) = background_repeat_fixture("no-repeat", "0px 0px");
    let mut single_scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut single_scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 4.0, 4.0),
        kurbo::Rect::new(0.0, 0.0, 4.0, 4.0),
        2.0,
        2.0,
        &single_position,
        &single,
        None,
    );
    let single_rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(single_scene, Affine::IDENTITY),
        4,
        4,
    );
    let pixel =
        |x: u32, y: u32| &single_rgba[((y * 4 + x) * 4) as usize..((y * 4 + x) * 4 + 4) as usize];
    assert_eq!(pixel(0, 0), &[255, 0, 0, 255]);
    assert_eq!(pixel(3, 3), &[0, 0, 0, 0]);
}

#[test]
fn background_origin_positions_independently_from_clip() {
    let decoded = raikiri_traits::DecodedImage::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
    let (position, repeat) = background_repeat_fixture("no-repeat", "0px 0px");
    // Border box 100x50 with 10px borders: padding positioning is inset to
    // (10,10)-(90,40) while painting stays the full border box. The lone tile
    // must sit at the positioning origin, not the painting origin.
    let positioning = kurbo::Rect::new(10.0, 10.0, 90.0, 40.0);
    let painting = kurbo::Rect::new(0.0, 0.0, 100.0, 50.0);
    let mut scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        positioning,
        painting,
        20.0,
        10.0,
        &position,
        &repeat,
        None,
    );
    assert_eq!(background_fill_count(&scene), 1);
    assert_eq!(background_fill_origins(&scene), vec![(10.0, 10.0)]);

    // Repeating from the same positioning origin must still cover the full
    // painting area, extending into the border ring.
    let (_, repeat_all) = background_repeat_fixture("repeat", "0px 0px");
    let mut tiled = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut tiled,
        &std::sync::Arc::new(decoded.clone()),
        positioning,
        painting,
        20.0,
        10.0,
        &position,
        &repeat_all,
        None,
    );
    let origins = background_fill_origins(&tiled);
    assert!(origins.contains(&(10.0, 10.0)));
    assert!(origins.contains(&(-10.0, 0.0)));
    assert!(origins.contains(&(90.0, 40.0)));
    let clip = tiled
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::PushClipLayer(clip) => Some(clip),
            _ => None,
        })
        .expect("origin/clip paint must clip to the painting area");
    assert_eq!(
        kurbo::Shape::bounding_box(&clip.clip),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0)
    );
}

#[test]
fn background_origin_and_clip_insets_follow_visual_boxes() {
    let area = kurbo::Rect::new(0.0, 0.0, 100.0, 50.0);
    let border = (10.0, 5.0, 10.0, 5.0);
    let padding = (7.0, 3.0, 7.0, 3.0);
    let mut warnings = Vec::new();
    let url = url::Url::parse("https://example.test/red.png").unwrap();
    let positioning = origin_inset_rect(
        area,
        raikiri_style::property::VisualBox::ContentBox,
        border,
        padding,
        Some(&url),
        &mut warnings,
    );
    assert!(warnings.is_empty());
    assert_eq!(positioning, kurbo::Rect::new(17.0, 8.0, 83.0, 42.0));
    let painting = clip_inset_rect(
        area,
        raikiri_style::property::VisualBox::PaddingBox,
        border,
        padding,
    )
    .expect("padding-box clip must produce a rect");
    assert_eq!(painting, kurbo::Rect::new(10.0, 5.0, 90.0, 45.0));
    assert!(
        clip_inset_rect(
            area,
            raikiri_style::property::VisualBox::Text,
            border,
            padding
        )
        .is_none()
    );
    assert!(
        clip_inset_rect(
            area,
            raikiri_style::property::VisualBox::BorderArea,
            border,
            padding
        )
        .is_none()
    );
    assert!(
        clip_inset_rect(
            area,
            raikiri_style::property::VisualBox::BorderAreaText,
            border,
            padding
        )
        .is_none()
    );
}

#[test]
fn background_rounded_corners_clip_url_images() {
    // Square corners skip the extra clip layer.
    assert!(
        rounded_background_path(
            0.0,
            0.0,
            100.0,
            50.0,
            &ComputedBorderRadius::all(ComputedLength(0.0)),
            (0.0, 0.0, 0.0, 0.0),
            (100.0, 50.0),
        )
        .is_none()
    );
    // A 12px radius produces a rounded clip matching the color path.
    let rounded = rounded_background_path(
        0.0,
        0.0,
        100.0,
        50.0,
        &ComputedBorderRadius::all(ComputedLength(12.0)),
        (0.0, 0.0, 0.0, 0.0),
        (100.0, 50.0),
    )
    .expect("nonzero radius must produce a rounded clip");
    let bounds = kurbo::Shape::bounding_box(&rounded);
    for (actual, expected) in [
        (bounds.x0, 0.0),
        (bounds.y0, 0.0),
        (bounds.x1, 100.0),
        (bounds.y1, 50.0),
    ] {
        assert!(
            (actual - expected).abs() < 0.001,
            "rounded clip bounds {bounds:?} must match painting area"
        );
    }
}

#[test]
fn background_clipped_to_an_area_the_borders_leave_empty_paints_nothing() {
    let mut authored = Border::new();
    authored.width = Length::Px(15.0);
    authored.style = BorderStyle::Solid;
    authored.color = BorderColor::Resolved(CssColor::BLACK);
    let side = resolve_border(
        authored,
        ComputedLength(16.0),
        None,
        &ResolveContext::new(ComputedLength(16.0)),
    );
    let border = raikiri_style::property::Sides {
        top: side,
        right: side,
        bottom: side,
        left: side,
    };
    let padding = Edges {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    // Borders of 15px leave no padding box in a 20px box.
    for clip in [
        raikiri_style::property::VisualBox::PaddingBox,
        raikiri_style::property::VisualBox::ContentBox,
    ] {
        let mut scene = Scene::new();
        let mut warnings = Vec::new();
        paint_element_background(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            20.0,
            20.0,
            0.0,
            0.0,
            CssColor {
                r: 0,
                g: 255,
                b: 0,
                a: 255,
            },
            &[{
                let mut layer = raikiri_style::ComputedBackgroundLayer::initial();
                layer.clip = clip;
                layer
            }],
            CssColor::BLACK,
            &ComputedBorderRadius::all(ComputedLength(0.0)),
            &border,
            &padding,
            BackgroundEnv::default(),
            None,
            &mut warnings,
        );
        assert_eq!(background_fill_count(&scene), 0);
        assert!(warnings.is_empty());
    }
}

#[test]
fn background_clip_text_warns_and_border_area_masks_images() {
    struct RedPixels;
    impl raikiri_traits::ImagePixelSource for RedPixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                2,
                2,
                vec![
                    255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255,
                ],
            )))
        }
    }
    let source = RedPixels;
    let zero_border = resolve_border(
        Border::new(),
        ComputedLength(16.0),
        None,
        &ResolveContext::new(ComputedLength(16.0)),
    );
    let border = raikiri_style::property::Sides {
        top: zero_border,
        right: zero_border,
        bottom: zero_border,
        left: zero_border,
    };
    let padding = Edges {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    // `text` and `border-area text` skip both color and image with a
    // visible warning.
    for clip in [
        raikiri_style::property::VisualBox::Text,
        raikiri_style::property::VisualBox::BorderAreaText,
    ] {
        let mut scene = Scene::new();
        let mut warnings = Vec::new();
        paint_element_background(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            100.0,
            50.0,
            0.0,
            0.0,
            CssColor {
                r: 0,
                g: 255,
                b: 0,
                a: 255,
            },
            &[{
                let mut layer = raikiri_style::ComputedBackgroundLayer::initial();
                layer.image = BackgroundImage::Url("https://example.test/red.png".into());
                layer.clip = clip;
                layer
            }],
            CssColor::BLACK,
            &ComputedBorderRadius::all(ComputedLength(0.0)),
            &border,
            &padding,
            BackgroundEnv::default(),
            Some(&source),
            &mut warnings,
        );
        assert!(!warnings.is_empty());
        assert_eq!(background_fill_count(&scene), 0);
    }

    // `border-area` paints color and image into a mask of the borders.
    let mut authored = Border::new();
    authored.width = Length::Px(10.0);
    authored.style = BorderStyle::Solid;
    authored.color = BorderColor::Resolved(CssColor::BLACK);
    let solid_border = resolve_border(
        authored,
        ComputedLength(16.0),
        None,
        &ResolveContext::new(ComputedLength(16.0)),
    );
    let ring_border = raikiri_style::property::Sides {
        top: solid_border,
        right: solid_border,
        bottom: solid_border,
        left: solid_border,
    };
    let mut ring = Scene::new();
    let mut ring_warnings = Vec::new();
    paint_element_background(
        &crate::walk::ImageBrushCache::default(),
        &mut ring,
        100.0,
        50.0,
        0.0,
        0.0,
        CssColor {
            r: 0,
            g: 255,
            b: 0,
            a: 255,
        },
        &[{
            let mut layer = raikiri_style::ComputedBackgroundLayer::initial();
            layer.image = BackgroundImage::Url("https://example.test/red.png".into());
            layer.clip = raikiri_style::property::VisualBox::BorderArea;
            layer
        }],
        CssColor::BLACK,
        &ComputedBorderRadius::all(ComputedLength(0.0)),
        &ring_border,
        &padding,
        BackgroundEnv::default(),
        Some(&source),
        &mut ring_warnings,
    );
    assert!(ring_warnings.is_empty(), "{ring_warnings:?}");
    let source_in = ring
        .commands
        .iter()
        .position(|command| {
            matches!(command, RenderCommand::PushLayer(layer)
                if layer.blend.compose == peniko::Compose::SrcIn)
        })
        .expect("the background is composited into the border mask");
    let (mask, background) = ring.commands.split_at(source_in);
    assert!(
        mask.iter().any(|command| {
            matches!(command, RenderCommand::Fill(fill)
                if fill.brush == anyrender::Paint::Solid(Color::BLACK))
        }),
        "the borders are drawn opaque as the mask"
    );
    assert!(background.iter().any(|command| {
        matches!(command, RenderCommand::Fill(fill) if matches!(fill.brush, anyrender::Paint::Image(_)))
    }));
}

#[test]
fn background_origin_unsupported_falls_back_with_warning() {
    let area = kurbo::Rect::new(0.0, 0.0, 100.0, 50.0);
    let mut warnings = Vec::new();
    let url = url::Url::parse("https://example.test/red.png").unwrap();
    let positioning = origin_inset_rect(
        area,
        raikiri_style::property::VisualBox::BorderArea,
        (10.0, 10.0, 10.0, 10.0),
        (0.0, 0.0, 0.0, 0.0),
        Some(&url),
        &mut warnings,
    );
    assert!(!warnings.is_empty());
    assert_eq!(positioning, kurbo::Rect::new(10.0, 10.0, 90.0, 40.0));
}

#[test]
fn page_and_canvas_backgrounds_separate_paint_and_position_areas() {
    // `@page` with a 10px border and 5px padding: border-box painting stays
    // full paper while content-box positioning insets by both.
    let area = kurbo::Rect::new(0.0, 0.0, 200.0, 100.0);
    let border = (10.0, 10.0, 10.0, 10.0);
    let padding = (5.0, 5.0, 5.0, 5.0);
    let mut warnings = Vec::new();
    let url = url::Url::parse("https://example.test/red.png").unwrap();
    let positioning = origin_inset_rect(
        area,
        raikiri_style::property::VisualBox::ContentBox,
        border,
        padding,
        Some(&url),
        &mut warnings,
    );
    let painting = clip_inset_rect(
        area,
        raikiri_style::property::VisualBox::BorderBox,
        border,
        padding,
    )
    .expect("border-box painting must exist");
    assert_eq!(positioning, kurbo::Rect::new(15.0, 15.0, 185.0, 85.0));
    assert_eq!(painting, area);

    // Canvas with nonzero page margins keeps the canvas layer inside the page:
    // the existing color test already covers the layer split, and the image
    // path reuses the same `canvas_rect` as its border box.
    let (document, cascade) = canvas_fixture(
        Some("@page { margin: 5px; }"),
        Some("background-color: blue"),
    );
    assert!(!raikiri_dom::page_margins(&cascade, PageBox::A4).is_zero());
    assert_eq!(fill_count(&document, &cascade), 2);
}

#[test]
fn background_space_and_round_paint_spec_correct_pixels() {
    let decoded = raikiri_traits::DecodedImage::new(1, 1, vec![255, 0, 0, 255]);
    // `space` with one 2px tile in a 3px positioning width fits once and
    // follows `background-position`; the gap stays transparent.
    let (space_position, space) = background_repeat_fixture("space", "0px 0px");
    let mut space_scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut space_scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 3.0, 2.0),
        kurbo::Rect::new(0.0, 0.0, 3.0, 2.0),
        2.0,
        2.0,
        &space_position,
        &space,
        None,
    );
    let space_rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(space_scene, kurbo::Affine::IDENTITY),
        3,
        2,
    );
    let space_pixel = |x: u32, y: u32| {
        let start = ((y * 3 + x) * 4) as usize;
        space_rgba[start..start + 4].to_vec()
    };
    assert_eq!(space_pixel(0, 0), vec![255, 0, 0, 255]);
    assert_eq!(space_pixel(2, 0), vec![0, 0, 0, 0]);

    // `round` rescales a 3px tile to exactly fill 4px, so all pixels are red.
    let (round_position, round) = background_repeat_fixture("round", "0px 0px");
    let mut round_scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut round_scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 4.0, 4.0),
        kurbo::Rect::new(0.0, 0.0, 4.0, 4.0),
        3.0,
        3.0,
        &round_position,
        &round,
        None,
    );
    let round_rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(round_scene, kurbo::Affine::IDENTITY),
        4,
        4,
    );
    for chunk in round_rgba.chunks_exact(4) {
        assert_eq!(chunk, &[255, 0, 0, 255]);
    }
}

#[test]
fn background_origin_clip_pixel_separation() {
    let decoded = raikiri_traits::DecodedImage::new(1, 1, vec![255, 0, 0, 255]);
    let (position, repeat) = background_repeat_fixture("no-repeat", "0px 0px");
    let mut scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(10.0, 10.0, 30.0, 30.0),
        kurbo::Rect::new(0.0, 0.0, 40.0, 40.0),
        20.0,
        20.0,
        &position,
        &repeat,
        None,
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, kurbo::Affine::IDENTITY),
        40,
        40,
    );
    let pixel = |x: u32, y: u32| {
        let start = ((y * 40 + x) * 4) as usize;
        rgba[start..start + 4].to_vec()
    };
    assert_eq!(pixel(0, 0), vec![0, 0, 0, 0]);
    assert_eq!(pixel(10, 10), vec![255, 0, 0, 255]);
    assert_eq!(pixel(29, 29), vec![255, 0, 0, 255]);
    assert_eq!(pixel(30, 30), vec![0, 0, 0, 0]);
}

#[test]
fn background_rounded_clip_pixel_corners() {
    let decoded = raikiri_traits::DecodedImage::new(1, 1, vec![255, 0, 0, 255]);
    let (position, repeat) = background_repeat_fixture("no-repeat", "0px 0px");
    let painting = kurbo::Rect::new(0.0, 0.0, 20.0, 20.0);
    let rounded = rounded_background_path(
        painting.x0,
        painting.y0,
        painting.x1,
        painting.y1,
        &ComputedBorderRadius::all(ComputedLength(8.0)),
        (0.0, 0.0, 0.0, 0.0),
        (20.0, 20.0),
    )
    .expect("rounded clip must exist");
    let mut scene = Scene::new();
    scene.push_clip_layer(kurbo::Affine::IDENTITY, &rounded);
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        painting,
        painting,
        20.0,
        20.0,
        &position,
        &repeat,
        None,
    );
    scene.pop_layer();
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, kurbo::Affine::IDENTITY),
        20,
        20,
    );
    let pixel = |x: u32, y: u32| {
        let start = ((y * 20 + x) * 4) as usize;
        rgba[start..start + 4].to_vec()
    };
    assert_eq!(pixel(10, 10), vec![255, 0, 0, 255]);
    assert_eq!(pixel(0, 0), vec![0, 0, 0, 0]);
}

#[test]
fn page_calc_padding_resolves_against_the_area_edge() {
    let (_document, cascade) = canvas_fixture(
        Some(
            "@page { margin: 5px; padding-left: calc(10% + 1em); padding-top: calc(10% - 50px); }",
        ),
        None,
    );
    let area = kurbo::Rect::new(0.0, 0.0, 200.0, 100.0);
    let (left, top, _, _) = page_padding_widths(&cascade, area);
    // 10% of 200px plus 1em (16px); the top sum folds below zero and clamps.
    assert_eq!(left, 36.0);
    assert_eq!(top, 0.0);
}

#[test]
fn page_background_borders_and_padding_inset_paint_and_position() {
    let (document, cascade) = canvas_fixture(
        Some("@page { margin: 5px; border: 4px solid black; padding: 3px; }"),
        None,
    );
    let area = kurbo::Rect::new(0.0, 0.0, 200.0, 100.0);
    let border = page_border_widths(&cascade, area);
    let padding = page_padding_widths(&cascade, area);
    // Nonzero page borders/padding must be visible to background geometry.
    assert!(border.0 > 0.0 && border.1 > 0.0);
    assert!(padding.0 > 0.0 || padding.1 > 0.0);
    let mut warnings = Vec::new();
    let url = url::Url::parse("https://example.test/red.png").unwrap();
    let positioning = origin_inset_rect(
        area,
        raikiri_style::property::VisualBox::ContentBox,
        border,
        padding,
        Some(&url),
        &mut warnings,
    );
    let painting = clip_inset_rect(
        area,
        raikiri_style::property::VisualBox::BorderBox,
        border,
        padding,
    )
    .expect("border-box painting must exist");
    assert!(warnings.is_empty());
    assert!(positioning.x0 > painting.x0);
    assert!(positioning.y0 > painting.y0);
    assert!(positioning.x1 < painting.x1);
    assert!(positioning.y1 < painting.y1);
    let _ = document;
}

#[test]
fn background_page_clip_and_origin_explicit_values() {
    let (_document, cascade) = canvas_fixture(
        Some(
            "@page { background-clip: padding-box; background-origin: content-box; background-image: url('https://example.test/red.png'); border: 4px solid black; padding: 3px; }",
        ),
        None,
    );
    assert_eq!(
        page_background_clip(&cascade),
        raikiri_style::property::VisualBox::PaddingBox
    );
    assert_eq!(
        page_background_origin(&cascade),
        raikiri_style::property::VisualBox::ContentBox
    );
    let area = kurbo::Rect::new(0.0, 0.0, 200.0, 100.0);
    assert_eq!(
        origin_inset_rect(
            area,
            raikiri_style::property::VisualBox::BorderBox,
            (10.0, 10.0, 10.0, 10.0),
            (5.0, 5.0, 5.0, 5.0),
            None,
            &mut Vec::new(),
        ),
        area
    );
    let content_painting = clip_inset_rect(
        area,
        raikiri_style::property::VisualBox::ContentBox,
        (10.0, 10.0, 10.0, 10.0),
        (5.0, 5.0, 5.0, 5.0),
    )
    .expect("content-box clip must produce a rect");
    assert_eq!(content_painting, kurbo::Rect::new(15.0, 15.0, 185.0, 85.0));
}

#[test]
fn background_page_images_ignore_clip_and_empty_area_skips() {
    struct RedPixels;
    impl raikiri_traits::ImagePixelSource for RedPixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                2,
                2,
                vec![
                    255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255,
                ],
            )))
        }
    }
    let source = RedPixels;
    let area = kurbo::Rect::new(0.0, 0.0, 100.0, 50.0);
    // The page background painting area is the whole page box whatever
    // `background-clip` says, unsupported clips included.
    for clip in ["text", "border-area text", "content-box, padding-box"] {
        let (document, cascade) = canvas_fixture(
            Some(&format!(
                "@page {{ background-image: url('https://example.test/red.png'), url('https://example.test/red.png'); background-clip: {clip}; border: 4px solid black; padding: 3px; }}"
            )),
            None,
        );
        let mut scene = Scene::new();
        let mut warnings = Vec::new();
        paint_page_background_image(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            &document,
            &cascade,
            PageBackgroundAreas {
                paper: area,
                border_box: area,
            },
            Some(&source),
            &mut warnings,
        );
        assert!(warnings.is_empty(), "{clip}: {warnings:?}");
        let clips: Vec<_> = scene
            .commands
            .iter()
            .filter_map(|command| match command {
                RenderCommand::PushClipLayer(layer) => {
                    Some(kurbo::Shape::bounding_box(&layer.clip))
                }
                _ => None,
            })
            .collect();
        assert_eq!(clips, vec![area, area], "{clip}");
    }

    // An empty page area skips without warning.
    let (document, empty_cascade) = canvas_fixture(
        Some("@page { background-image: url('https://example.test/red.png'); }"),
        None,
    );
    let mut empty_scene = Scene::new();
    let mut empty_warnings = Vec::new();
    paint_page_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut empty_scene,
        &document,
        &empty_cascade,
        PageBackgroundAreas {
            paper: kurbo::Rect::new(0.0, 0.0, 0.0, 10.0),
            border_box: kurbo::Rect::new(0.0, 0.0, 0.0, 10.0),
        },
        Some(&source),
        &mut empty_warnings,
    );
    assert!(empty_warnings.is_empty());
    assert_eq!(background_fill_count(&empty_scene), 0);
}

#[test]
fn background_page_image_position_follows_each_axis_list() {
    struct RedPixels;
    impl raikiri_traits::ImagePixelSource for RedPixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                2,
                2,
                vec![
                    255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255,
                ],
            )))
        }
    }
    let paper = kurbo::Rect::new(0.0, 0.0, 200.0, 100.0);
    let page_box = kurbo::Rect::new(10.0, 10.0, 190.0, 90.0);
    // The 2px image sits in the 180px by 80px page box: 100% is 178px and
    // 78px past its start edge.
    let image = "url('https://example.test/red.png')";
    for (declarations, expected) in [
        (
            format!("background-image: {image}; background-position: 100% 100%"),
            vec![(188.0, 88.0)],
        ),
        // An axis longhand after the shorthand replaces only its own axis.
        (
            format!(
                "background-image: {image}; background-position: 100% 100%; \
                 background-position-x: 0%"
            ),
            vec![(10.0, 88.0)],
        ),
        // The `background` shorthand sets both axes.
        (
            format!("background: {image} no-repeat 100% 0%"),
            vec![(188.0, 10.0)],
        ),
        // The one-item `x` list serves both layers while `y` has one value each.
        (
            format!(
                "background-image: {image}, {image}; background-position-x: 0%; \
                 background-position-y: 0%, 100%"
            ),
            vec![(10.0, 88.0), (10.0, 10.0)],
        ),
    ] {
        let (document, cascade) = canvas_fixture(
            Some(&format!(
                "@page {{ margin: 10px; background-repeat: no-repeat; \
                 background-origin: border-box; {declarations} }}"
            )),
            None,
        );
        let mut scene = Scene::new();
        let mut warnings = Vec::new();
        paint_page_background_image(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            &document,
            &cascade,
            PageBackgroundAreas {
                paper,
                border_box: page_box,
            },
            Some(&RedPixels),
            &mut warnings,
        );
        assert!(warnings.is_empty(), "{declarations}: {warnings:?}");
        // The last layer paints first.
        assert_eq!(background_fill_origins(&scene), expected, "{declarations}");
    }
}

#[test]
fn background_page_image_origin_starts_at_the_page_box_inside_the_margins() {
    struct RedPixels;
    impl raikiri_traits::ImagePixelSource for RedPixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                2,
                2,
                vec![
                    255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255,
                ],
            )))
        }
    }
    let paper = kurbo::Rect::new(0.0, 0.0, 200.0, 100.0);
    let page_box = kurbo::Rect::new(10.0, 10.0, 190.0, 90.0);
    // The image starts at the edge its origin names, counted from the page
    // box inside the margins, and still paints over the whole paper.
    for (origin, expected) in [
        ("border-box", (10.0, 10.0)),
        ("padding-box", (14.0, 14.0)),
        ("content-box", (17.0, 17.0)),
    ] {
        let (document, cascade) = canvas_fixture(
            Some(&format!(
                "@page {{ margin: 10px; border: 4px solid black; padding: 3px; background-image: url('https://example.test/red.png'); background-repeat: no-repeat; background-origin: {origin}; }}"
            )),
            None,
        );
        let mut scene = Scene::new();
        let mut warnings = Vec::new();
        paint_page_background_image(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            &document,
            &cascade,
            PageBackgroundAreas {
                paper,
                border_box: page_box,
            },
            Some(&RedPixels),
            &mut warnings,
        );
        assert!(warnings.is_empty(), "{origin}: {warnings:?}");
        assert_eq!(background_fill_origins(&scene), vec![expected], "{origin}");
    }

    // A percentage size resolves against the page box too: half of its 180px
    // by 80px is 90px by 40px, which scales the 2px image by 45 and 20.
    let (document, cascade) = canvas_fixture(
        Some(
            "@page { margin: 10px; background-image: url('https://example.test/red.png'); background-repeat: no-repeat; background-origin: border-box; background-size: 50% 50%; }",
        ),
        None,
    );
    let mut scene = Scene::new();
    paint_page_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &document,
        &cascade,
        PageBackgroundAreas {
            paper,
            border_box: page_box,
        },
        Some(&RedPixels),
        &mut Vec::new(),
    );
    let fill = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => Some(fill),
            _ => None,
        })
        .expect("the image is filled");
    assert_eq!(
        fill.transform.as_coeffs(),
        [45.0, 0.0, 0.0, 20.0, 10.0, 10.0]
    );

    // A fixed layer is positioned in the page box with its margins, the whole
    // paper, whatever its origin.
    for origin in ["border-box", "padding-box", "content-box"] {
        let (document, cascade) = canvas_fixture(
            Some(&format!(
                "@page {{ margin: 10px; border: 4px solid black; padding: 3px; background-image: url('https://example.test/red.png'); background-repeat: no-repeat; background-attachment: fixed; background-origin: {origin}; }}"
            )),
            None,
        );
        let mut scene = Scene::new();
        paint_page_background_image(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            &document,
            &cascade,
            PageBackgroundAreas {
                paper,
                border_box: page_box,
            },
            Some(&RedPixels),
            &mut Vec::new(),
        );
        assert_eq!(
            background_fill_origins(&scene),
            vec![(0.0, 0.0)],
            "fixed, {origin}"
        );
    }
}

#[test]
fn background_canvas_image_paints_inside_margins_with_origin_clip() {
    struct RedPixels;
    impl raikiri_traits::ImagePixelSource for RedPixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                2,
                2,
                vec![
                    255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255,
                ],
            )))
        }
    }
    let source = RedPixels;
    let (document, cascade) = canvas_fixture(
        Some("@page { margin: 5px; }"),
        Some(
            "background-image: url('https://example.test/red.png'); border: 4px solid black; padding: 2px;",
        ),
    );
    let area = kurbo::Rect::new(5.0, 5.0, 100.0, 50.0);
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_canvas_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &document,
        &cascade,
        &CanvasArea::new(area, area, None),
        Some(&source),
        &mut warnings,
    );
    assert!(warnings.is_empty());
    assert!(!scene.commands.is_empty());

    // `background-clip` has no effect on a propagated background: every
    // layer paints over the whole canvas area, whatever its clip.
    for clip in ["text", "content-box, border-box"] {
        let (_, clip_cascade) = canvas_fixture(
            Some("@page { margin: 5px; }"),
            Some(&format!(
                "background-image: url('https://example.test/red.png'), url('https://example.test/red.png'); background-clip: {clip}; border: 4px solid black; padding: 2px;"
            )),
        );
        let mut clip_scene = Scene::new();
        let mut clip_warnings = Vec::new();
        paint_canvas_background_image(
            &crate::walk::ImageBrushCache::default(),
            &mut clip_scene,
            &document,
            &clip_cascade,
            &CanvasArea::new(area, area, None),
            Some(&source),
            &mut clip_warnings,
        );
        assert!(clip_warnings.is_empty(), "{clip}: {clip_warnings:?}");
        let clips: Vec<_> = clip_scene
            .commands
            .iter()
            .filter_map(|command| match command {
                RenderCommand::PushClipLayer(layer) => {
                    Some(kurbo::Shape::bounding_box(&layer.clip))
                }
                _ => None,
            })
            .collect();
        assert_eq!(clips, vec![area, area], "{clip}");
    }
}

#[test]
fn background_rounded_color_and_image_are_clipped_to_the_curve_together() {
    struct BluePixels;
    impl raikiri_traits::ImagePixelSource for BluePixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                2,
                2,
                [0, 0, 255, 255].repeat(4),
            )))
        }
    }
    let border = resolve_border(
        Border::new(),
        ComputedLength(16.0),
        None,
        &ResolveContext::new(ComputedLength(16.0)),
    );
    let sides = raikiri_style::property::Sides {
        top: border,
        right: border,
        bottom: border,
        left: border,
    };
    let padding = Edges {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    let render = |color: CssColor| {
        let mut scene = Scene::new();
        scene.fill(
            peniko::Fill::NonZero,
            kurbo::Affine::IDENTITY,
            peniko::Color::from_rgba8(255, 255, 255, 255),
            None,
            &kurbo::Rect::new(0.0, 0.0, 20.0, 20.0),
        );
        let mut layer = raikiri_style::ComputedBackgroundLayer::initial();
        layer.image = BackgroundImage::Url("https://example.test/blue.png".into());
        paint_element_background(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            20.0,
            20.0,
            0.0,
            0.0,
            color,
            &[layer],
            CssColor::BLACK,
            &ComputedBorderRadius::all(ComputedLength(8.0)),
            &sides,
            &padding,
            BackgroundEnv::default(),
            Some(&BluePixels),
            &mut Vec::new(),
        );
        anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |out| out.append_scene(scene, kurbo::Affine::IDENTITY),
            20,
            20,
        )
    };
    // The opaque blue image covers the red color, so the box looks the same
    // with or without the color. Each clipped on its own, the antialiased
    // edge would take the color and then the image over it, and show a red
    // rim.
    let image_only = render(CssColor::TRANSPARENT);
    let with_color = render(CssColor {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    });
    assert!(
        image_only
            .chunks_exact(4)
            .any(|pixel| pixel[0] > 0 && pixel[0] < 255),
        "the curve antialiases some pixel"
    );
    for (index, (plain, colored)) in image_only.iter().zip(&with_color).enumerate() {
        assert!(
            plain.abs_diff(*colored) <= 1,
            "byte {index}: {plain} vs {colored}"
        );
    }
}

fn bordered_sides(
    width: f32,
    style: BorderStyle,
    color: BorderColor,
) -> raikiri_style::property::Sides<raikiri_style::resolve::ComputedBorder> {
    let mut authored = Border::new();
    authored.width = Length::Px(width);
    authored.style = style;
    authored.color = color;
    let border = resolve_border(
        authored,
        ComputedLength(16.0),
        None,
        &ResolveContext::new(ComputedLength(16.0)),
    );
    raikiri_style::property::Sides {
        top: border,
        right: border,
        bottom: border,
        left: border,
    }
}

#[test]
fn fixed_background_viewport_is_the_page_area_outside_any_fixed_containing_block() {
    let page_area = kurbo::Rect::new(10.0, 20.0, 110.0, 220.0);
    assert_eq!(
        fixed_background_viewport(page_area, Affine::IDENTITY, false),
        Some(page_area)
    );
    // Inside or at a containing block for fixed boxes, a transformed box
    // for one, the layer scrolls with its box.
    assert_eq!(
        fixed_background_viewport(page_area, Affine::IDENTITY, true),
        None
    );
    // A transformed root carries the whole page with it.
    assert_eq!(
        fixed_background_viewport(page_area, Affine::scale(2.0), false),
        None
    );
}

#[test]
fn fixed_background_layer_is_positioned_in_the_page_area_and_clipped_to_its_box() {
    struct RedPixels;
    impl raikiri_traits::ImagePixelSource for RedPixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                2,
                2,
                [255, 0, 0, 255].repeat(4),
            )))
        }
    }
    let border = bordered_sides(2.0, BorderStyle::Solid, BorderColor::CurrentColor);
    let padding = Edges {
        top: 3.0,
        right: 3.0,
        bottom: 3.0,
        left: 3.0,
    };
    let page_area = kurbo::Rect::new(0.0, 0.0, 200.0, 100.0);
    let origins = |attachment, origin, fixed_viewport| {
        let mut scene = Scene::new();
        let mut layer = raikiri_style::ComputedBackgroundLayer::initial();
        layer.image = BackgroundImage::Url("https://example.test/red.png".into());
        layer.repeat = background_repeat_fixture("no-repeat", "0 0").1;
        layer.attachment = attachment;
        layer.origin = origin;
        paint_element_background(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            100.0,
            50.0,
            50.0,
            30.0,
            CssColor::TRANSPARENT,
            &[layer],
            CssColor::BLACK,
            &ComputedBorderRadius::all(ComputedLength(0.0)),
            &border,
            &padding,
            BackgroundEnv {
                fixed_viewport,
                ..BackgroundEnv::default()
            },
            Some(&RedPixels),
            &mut Vec::new(),
        );
        background_fill_origins(&scene)
    };
    use raikiri_style::property::BackgroundAttachment::{Fixed, Scroll};
    // A scroll layer starts at its padding box; a fixed one at the page area,
    // whatever its origin.
    assert_eq!(
        origins(Scroll, VisualBox::PaddingBox, Some(page_area)),
        vec![(52.0, 32.0)]
    );
    for origin in [
        VisualBox::BorderBox,
        VisualBox::PaddingBox,
        VisualBox::ContentBox,
    ] {
        assert_eq!(
            origins(Fixed, origin, Some(page_area)),
            vec![(0.0, 0.0)],
            "{origin:?}"
        );
    }
    // Without a page area, as inside a transform, a fixed layer scrolls.
    assert_eq!(
        origins(Fixed, VisualBox::PaddingBox, None),
        vec![(52.0, 32.0)]
    );
}

#[test]
fn tile_spans_snap_each_edge_to_the_device_grid() {
    use raikiri_style::property::BackgroundRepeatKeyword::{NoRepeat, Repeat, Round, Space};
    // Without a grid (a vector output) nothing moves.
    assert_eq!(
        tile_spans(&[68.25], 38.5, NoRepeat, None),
        vec![(68.25, 38.5)]
    );
    // Each edge goes to its nearest device pixel, so the tile grows from the
    // fractional 68.25..106.75 to the whole-pixel 68..107.
    assert_eq!(
        tile_spans(&[68.25], 38.5, NoRepeat, Some((1.0, 0.0))),
        vec![(68.0, 39.0)]
    );
    // Two device pixels per CSS pixel snap to half pixels.
    assert_eq!(
        tile_spans(&[68.3], 38.5, NoRepeat, Some((2.0, 0.0))),
        vec![(68.5, 38.5)]
    );
    // The grid offset shifts the pixel boundaries.
    assert_eq!(
        tile_spans(&[10.0], 4.0, NoRepeat, Some((1.0, 0.5))),
        vec![(10.5, 4.0)]
    );
    // `space` tiles are snapped one by one, so their lengths may differ.
    assert_eq!(
        tile_spans(&[0.0, 10.5, 21.0], 5.5, Space, Some((1.0, 0.0))),
        vec![(0.0, 6.0), (11.0, 5.0), (21.0, 6.0)]
    );
    // A `repeat` axis keeps its origin tile, with a whole-pixel pitch of at
    // least one device pixel.
    assert_eq!(
        tile_spans(&[10.2, 11.0, 11.8], 0.8, Repeat, Some((1.0, 0.0))),
        vec![(10.0, 1.0)]
    );
    assert_eq!(
        tile_spans(&[10.0], 116.8, Repeat, Some((1.0, 0.0))),
        vec![(10.0, 117.0)]
    );
    assert_eq!(
        tile_spans(&[10.0], 0.1, Repeat, Some((2.0, 0.0))),
        vec![(10.0, 0.5)]
    );
    assert_eq!(tile_spans(&[10.2], 0.8, Repeat, None), vec![(10.2, 0.8)]);
    // A `round` axis keeps the pitch that fits its area.
    assert_eq!(
        tile_spans(&[10.2, 20.4], 10.2, Round, Some((1.0, 0.0))),
        vec![(10.2, 10.2)]
    );
    assert!(tile_spans(&[], 1.0, Repeat, Some((1.0, 0.0))).is_empty());
}

#[test]
fn tile_spans_keep_a_positive_length_on_a_mirrored_grid() {
    use raikiri_style::property::BackgroundRepeatKeyword::{NoRepeat, Repeat};
    // A reflection gives the grid a negative scale, but a tile is still as
    // long as its device pixels, and its edges still go to the nearest pixel.
    assert_eq!(
        tile_spans(&[3.4], 10.0, Repeat, Some((-1.0, 0.0))),
        vec![(3.0, 10.0)]
    );
    assert_eq!(
        tile_spans(&[3.4], 0.2, Repeat, Some((-2.0, 0.0))),
        vec![(3.5, 0.5)]
    );
    assert_eq!(
        tile_spans(&[68.25], 38.5, NoRepeat, Some((-1.0, 0.0))),
        vec![(68.0, 39.0)]
    );
    // A grid without a usable scale leaves the tiles where they are.
    for scale in [0.0, f64::INFINITY, f64::NAN] {
        assert_eq!(
            tile_spans(&[3.4], 10.0, Repeat, Some((scale, 0.0))),
            vec![(3.4, 10.0)]
        );
    }
}

#[test]
fn tile_spans_keep_a_tile_thinner_than_a_device_pixel() {
    use raikiri_style::property::BackgroundRepeatKeyword::{NoRepeat, Space};
    // Both edges of the tile round to the same device pixel boundary, which
    // would leave it no length at all; it keeps its own span instead.
    assert_eq!(
        tile_spans(&[10.1], 0.2, NoRepeat, Some((1.0, 0.0))),
        vec![(10.1, 0.2)]
    );
    assert_eq!(
        tile_spans(&[10.1, 20.1], 0.2, Space, Some((1.0, 0.0))),
        vec![(10.1, 0.2), (20.1, 0.2)]
    );
    assert_eq!(
        tile_spans(&[10.1], 0.2, NoRepeat, Some((-1.0, 0.0))),
        vec![(10.1, 0.2)]
    );
    // A tile whose edges land on different boundaries is still snapped.
    assert_eq!(
        tile_spans(&[10.4], 0.2, NoRepeat, Some((1.0, 0.0))),
        vec![(10.0, 1.0)]
    );
    // When one tile of a `space` axis collapses, its neighbors stay unsnapped
    // with it: the first tile would otherwise stay at 0.1..0.3 and overlap the
    // second one, which snaps to 0..1.
    assert_eq!(
        tile_spans(&[0.1, 0.4], 0.2, Space, Some((1.0, 0.0))),
        vec![(0.1, 0.2), (0.4, 0.2)]
    );
}

#[test]
fn a_snapped_repeat_keeps_the_phase_of_the_placed_tile() {
    use raikiri_style::property::BackgroundRepeatKeyword::{NoRepeat, Repeat};
    // A 1.6px tile placed at 0.2px repeats every 2 device pixels from device
    // pixel 0, whichever tile covers the start of the painting area.
    let grid = Some((1.0, 0.0));
    for (painting_start, covering_start) in [(-1.0, -1.4), (0.0, 0.2), (3.5, 3.4)] {
        let spans = axis_tile_spans(&[covering_start], 1.6, Repeat, (0.2, painting_start), grid);
        let [(start, pitch)] = spans[..] else {
            panic!("a repeat axis keeps one tile: {spans:?}");
        };
        assert_eq!(pitch, 2.0);
        assert_eq!(start % 2.0, 0.0, "{spans:?} is off the lattice 0, 2, 4");
        assert!(
            start <= painting_start && painting_start < start + pitch,
            "{spans:?} does not cover {painting_start}"
        );
    }
    // Without a grid the tile that covers the painting start is kept as it is.
    let unsnapped = axis_tile_spans(&[-1.4], 1.6, Repeat, (0.2, -1.0), None);
    assert_eq!(unsnapped.len(), 1);
    assert!((unsnapped[0].0 + 1.4).abs() < 1e-9 && unsnapped[0].1 == 1.6);
    // Other keywords are snapped from their own tiles.
    assert_eq!(
        axis_tile_spans(&[10.4], 0.2, NoRepeat, (10.4, 0.0), grid),
        vec![(10.0, 1.0)]
    );
}

#[test]
fn background_tile_is_placed_unsnapped_and_drawn_on_device_pixels() {
    struct BluePixels;
    impl raikiri_traits::ImagePixelSource for BluePixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                4,
                4,
                [0, 0, 255, 255].repeat(16),
            )))
        }
    }
    let (position, repeat) = background_repeat_fixture("no-repeat", "center");
    let border = bordered_sides(0.0, BorderStyle::None, BorderColor::CurrentColor);
    let padding = Edges {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    // The red channel of row 5 of a white 40x10 canvas holding a box that is
    // `width` wide at x = 10.5 and centers a 4x4 blue image.
    let row = |width: f32, device_grid: Option<DeviceGrid>| {
        let mut scene = Scene::new();
        scene.fill(
            peniko::Fill::NonZero,
            kurbo::Affine::IDENTITY,
            peniko::Color::from_rgba8(255, 255, 255, 255),
            None,
            &kurbo::Rect::new(0.0, 0.0, 40.0, 10.0),
        );
        let mut layer = raikiri_style::ComputedBackgroundLayer::initial();
        layer.image = BackgroundImage::Url("https://example.test/blue.png".into());
        layer.position = position;
        layer.repeat = repeat;
        paint_element_background(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            width,
            10.0,
            10.5,
            0.0,
            CssColor::TRANSPARENT,
            &[layer],
            CssColor::BLACK,
            &ComputedBorderRadius::all(ComputedLength(0.0)),
            &border,
            &padding,
            BackgroundEnv {
                device_grid,
                ..BackgroundEnv::default()
            },
            Some(&BluePixels),
            &mut Vec::new(),
        );
        let buffer = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |out| out.append_scene(scene, kurbo::Affine::IDENTITY),
            40,
            10,
        );
        (0..40)
            .map(|x| buffer[(5 * 40 + x) * 4])
            .collect::<Vec<u8>>()
    };
    // The box is 21 wide at 10.5, so its center puts the image at 19..23. The
    // painting box rounds to 11..32, but the image keeps the unsnapped
    // position instead of moving to 19.5.
    let snapped = row(21.0, Some(DeviceGrid::uniform(1.0)));
    assert_eq!(snapped[18], 255, "left of the image");
    assert!(snapped[19..23].iter().all(|red| *red == 0), "{snapped:?}");
    assert_eq!(snapped[23], 255, "right of the image");
    // Centered in 22, the image straddles half pixels at 19.5..23.5. A grid
    // moves it onto whole pixels; without one it keeps the half pixels.
    let on_grid = row(22.0, Some(DeviceGrid::uniform(1.0)));
    assert_eq!(on_grid[19], 255);
    assert!(on_grid[20..24].iter().all(|red| *red == 0), "{on_grid:?}");
    assert_eq!(on_grid[24], 255);
    let off_grid = row(22.0, None);
    assert!(
        (1..255).contains(&off_grid[19]) && (1..255).contains(&off_grid[23]),
        "{off_grid:?}"
    );
}

#[test]
fn border_hides_background_edge_needs_an_opaque_continuous_border_on_every_side() {
    let green = BorderColor::Resolved(CssColor {
        r: 0,
        g: 128,
        b: 0,
        a: 255,
    });
    let translucent = BorderColor::Resolved(CssColor {
        r: 0,
        g: 128,
        b: 0,
        a: 128,
    });
    let hides = |sides: &_| border_hides_background_edge(sides, CssColor::BLACK);
    for style in [
        BorderStyle::Solid,
        BorderStyle::Groove,
        BorderStyle::Ridge,
        BorderStyle::Inset,
        BorderStyle::Outset,
    ] {
        assert!(hides(&bordered_sides(4.0, style, green)), "{style:?}");
    }
    assert!(hides(&bordered_sides(
        4.0,
        BorderStyle::Solid,
        BorderColor::CurrentColor
    )));
    assert!(
        !border_hides_background_edge(
            &bordered_sides(4.0, BorderStyle::Solid, BorderColor::CurrentColor),
            CssColor {
                r: 0,
                g: 0,
                b: 0,
                a: 128,
            },
        ),
        "currentcolor takes the translucent text color"
    );
    assert!(!hides(&bordered_sides(
        4.0,
        BorderStyle::Solid,
        translucent
    )));
    assert!(!hides(&bordered_sides(0.0, BorderStyle::Solid, green)));
    assert!(!hides(&bordered_sides(4.0, BorderStyle::None, green)));
    assert!(!hides(&bordered_sides(4.0, BorderStyle::Dotted, green)));
    assert!(!hides(&bordered_sides(4.0, BorderStyle::Dashed, green)));
    // A double border has a gap between its lines until it is wide enough.
    assert!(!hides(&bordered_sides(4.0, BorderStyle::Double, green)));
    assert!(hides(&bordered_sides(6.0, BorderStyle::Double, green)));
    let mut one_side_open = bordered_sides(4.0, BorderStyle::Solid, green);
    one_side_open.left = bordered_sides(4.0, BorderStyle::Dashed, green).left;
    assert!(!hides(&one_side_open));
}

#[test]
fn background_is_pulled_in_from_a_rounded_edge_only_when_the_border_hides_it() {
    let green = BorderColor::Resolved(CssColor {
        r: 0,
        g: 128,
        b: 0,
        a: 255,
    });
    let padding = Edges {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    let red = CssColor {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    // The red channel of the pixel at `(x, y)` of a 20x20 box painted over white.
    let red_at = |sides: &_, radius: f32, border_hides_edge: bool, (x, y): (usize, usize)| {
        let mut scene = Scene::new();
        scene.fill(
            peniko::Fill::NonZero,
            kurbo::Affine::IDENTITY,
            peniko::Color::from_rgba8(255, 255, 255, 255),
            None,
            &kurbo::Rect::new(0.0, 0.0, 20.0, 20.0),
        );
        paint_element_background(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            20.0,
            20.0,
            0.0,
            0.0,
            red,
            &[raikiri_style::ComputedBackgroundLayer::initial()],
            CssColor::BLACK,
            &ComputedBorderRadius::all(ComputedLength(radius)),
            sides,
            &padding,
            BackgroundEnv {
                border_hides_edge,
                ..BackgroundEnv::default()
            },
            None,
            &mut Vec::new(),
        );
        let buffer = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |out| out.append_scene(scene, kurbo::Affine::IDENTITY),
            20,
            20,
        );
        // Blue drops from 255 to 0 as the red covers the white.
        255 - buffer[(y * 20 + x) * 4 + 2]
    };
    let solid = bordered_sides(4.0, BorderStyle::Solid, green);
    let double = bordered_sides(6.0, BorderStyle::Double, green);
    // Along the straight top edge, the border covers the first four rows.
    // Left alone, the background reaches the very edge.
    assert_eq!(red_at(&solid, 8.0, false, (10, 0)), 255);
    // Pulled in by half the border width, rows 0 and 1 stay clear and row 2
    // is painted.
    assert_eq!(red_at(&solid, 8.0, true, (10, 0)), 0);
    assert_eq!(red_at(&solid, 8.0, true, (10, 1)), 0);
    assert_eq!(red_at(&solid, 8.0, true, (10, 2)), 255);
    // A double border pulls in by a sixth of its width: one row.
    assert_eq!(red_at(&double, 8.0, true, (10, 0)), 0);
    assert_eq!(red_at(&double, 8.0, true, (10, 1)), 255);
    // Square corners have no antialiased fringe to avoid.
    assert_eq!(red_at(&solid, 0.0, true, (10, 0)), 255);
}

#[test]
fn background_element_origins_clips_and_rounded_images() {
    struct RedPixels;
    impl raikiri_traits::ImagePixelSource for RedPixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                2,
                2,
                vec![
                    255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255,
                ],
            )))
        }
    }
    let source = RedPixels;
    let zero_border = resolve_border(
        Border::new(),
        ComputedLength(16.0),
        None,
        &ResolveContext::new(ComputedLength(16.0)),
    );
    let zero_sides = raikiri_style::property::Sides {
        top: zero_border,
        right: zero_border,
        bottom: zero_border,
        left: zero_border,
    };
    let padding = Edges {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    // Border-box origin and content-box clip with padding.
    let mut padded = Edges {
        top: 5.0,
        right: 5.0,
        bottom: 5.0,
        left: 5.0,
    };
    let _ = &mut padded;
    let content_padding = Edges {
        top: 5.0,
        right: 5.0,
        bottom: 5.0,
        left: 5.0,
    };
    let (no_repeat_position, no_repeat) = background_repeat_fixture("no-repeat", "0px 0px");
    for (origin, clip) in [
        (
            raikiri_style::property::VisualBox::BorderBox,
            raikiri_style::property::VisualBox::BorderBox,
        ),
        (
            raikiri_style::property::VisualBox::ContentBox,
            raikiri_style::property::VisualBox::ContentBox,
        ),
    ] {
        let mut scene = Scene::new();
        let mut warnings = Vec::new();
        paint_element_background(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            100.0,
            50.0,
            0.0,
            0.0,
            CssColor {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
            &[{
                let mut layer = raikiri_style::ComputedBackgroundLayer::initial();
                layer.image = BackgroundImage::Url("https://example.test/red.png".into());
                layer.clip = clip;
                layer.origin = origin;
                layer.position = no_repeat_position;
                layer.repeat = no_repeat;
                layer
            }],
            CssColor::BLACK,
            &ComputedBorderRadius::all(ComputedLength(0.0)),
            &zero_sides,
            &content_padding,
            BackgroundEnv::default(),
            Some(&source),
            &mut warnings,
        );
        assert!(warnings.is_empty());
        // A transparent color emits no fill; only the single image tile.
        assert_eq!(background_fill_count(&scene), 1);
    }

    // Invalid element origin warns and falls back.
    let mut warn_scene = Scene::new();
    let mut warn_warnings = Vec::new();
    paint_element_background(
        &crate::walk::ImageBrushCache::default(),
        &mut warn_scene,
        100.0,
        50.0,
        0.0,
        0.0,
        CssColor {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        },
        &[{
            let mut layer = raikiri_style::ComputedBackgroundLayer::initial();
            layer.image = BackgroundImage::Url("https://example.test/red.png".into());
            layer.clip = raikiri_style::property::VisualBox::BorderBox;
            layer.origin = raikiri_style::property::VisualBox::Text;
            layer
        }],
        CssColor::BLACK,
        &ComputedBorderRadius::all(ComputedLength(0.0)),
        &zero_sides,
        &padding,
        BackgroundEnv::default(),
        Some(&source),
        &mut warn_warnings,
    );
    assert!(!warn_warnings.is_empty());

    // Zero-border border-area falls back to border-box and paints the image.
    let mut fallback = Scene::new();
    let mut fallback_warnings = Vec::new();
    paint_element_background(
        &crate::walk::ImageBrushCache::default(),
        &mut fallback,
        100.0,
        50.0,
        0.0,
        0.0,
        CssColor {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        },
        &[{
            let mut layer = raikiri_style::ComputedBackgroundLayer::initial();
            layer.image = BackgroundImage::Url("https://example.test/red.png".into());
            layer.clip = raikiri_style::property::VisualBox::BorderArea;
            layer.position = no_repeat_position;
            layer.repeat = no_repeat;
            layer
        }],
        CssColor::BLACK,
        &ComputedBorderRadius::all(ComputedLength(0.0)),
        &zero_sides,
        &padding,
        BackgroundEnv::default(),
        Some(&source),
        &mut fallback_warnings,
    );
    assert!(fallback_warnings.is_empty());
    // The transparent color emits no fill; only the single image tile.
    assert_eq!(background_fill_count(&fallback), 1);

    // Rounded element image pushes a rounded clip layer.
    let mut rounded = Scene::new();
    let mut rounded_warnings = Vec::new();
    paint_element_background(
        &crate::walk::ImageBrushCache::default(),
        &mut rounded,
        20.0,
        20.0,
        0.0,
        0.0,
        CssColor {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        },
        &[{
            let mut layer = raikiri_style::ComputedBackgroundLayer::initial();
            layer.image = BackgroundImage::Url("https://example.test/red.png".into());
            layer.clip = raikiri_style::property::VisualBox::BorderBox;
            layer.origin = raikiri_style::property::VisualBox::BorderBox;
            layer
        }],
        CssColor::BLACK,
        &ComputedBorderRadius::all(ComputedLength(8.0)),
        &zero_sides,
        &padding,
        BackgroundEnv::default(),
        Some(&source),
        &mut rounded_warnings,
    );
    assert!(rounded_warnings.is_empty());
    assert!(
        rounded
            .commands
            .iter()
            .filter(|c| matches!(c, RenderCommand::PushClipLayer(_)))
            .count()
            >= 2
    );
}

fn fixed_margin_box() -> raikiri_dom::MarginBox {
    let mut margin_box = raikiri_dom::MarginBox::new(
        raikiri_style::PageMarginBoxSlot::TopCenter,
        PaintRect::new(0.0, 0.0, 100.0, 50.0),
    );
    margin_box.background_color = Some(CssColor {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    });
    margin_box
}

fn margin_box_image(
    origin: VisualBox,
    clip: VisualBox,
) -> Option<raikiri_dom::MarginBoxBackgroundImage> {
    margin_box_image_from(origin, clip, "url(https://example.test/red.png)")
}

fn margin_box_image_from(
    origin: VisualBox,
    clip: VisualBox,
    background_image: &str,
) -> Option<raikiri_dom::MarginBoxBackgroundImage> {
    // The image layer comes from a laid-out box: the layer has no public
    // constructor.
    let (document, cascade) = {
        let mut document = Document::new();
        let html = document.append_element(Some(0), "html", Some("display:block"));
        let style = document.append_element(Some(html), "style", None::<&str>);
        document.append_text(
            style,
            format!(
                "@page {{ margin: 10px; @top-center {{ content: ''; \
                   background-image: {background_image} }} }}"
            ),
        );
        let rules = build_rule_tree(&document);
        let cascade = cascade(&document, &rules).expect("cascade Ok");
        (document, cascade)
    };
    let laid_out = raikiri_dom::page_margin_boxes(
        &document,
        &cascade,
        &cascade.page,
        PageBox::A4,
        raikiri_dom::MarginBoxPageContext::new(0, 1, false),
    );
    let mut image = laid_out
        .into_iter()
        .next()?
        .background_layers
        .into_iter()
        .next()?;
    assert_eq!(image.url, "https://example.test/red.png");
    image.origin = origin;
    image.clip = clip;
    Some(image)
}

#[test]
fn a_margin_box_image_set_background_keeps_its_density() {
    let image = margin_box_image_from(
        VisualBox::PaddingBox,
        VisualBox::BorderBox,
        "image-set(url(https://example.test/red.png) 2x)",
    )
    .expect("image layer");
    assert_eq!(
        image.density,
        raikiri_style::property::ImageDensity::new(2.0).unwrap()
    );

    let mut margin_box = fixed_margin_box();
    margin_box.background_layers = vec![image];
    struct TwoByTwo;
    impl raikiri_traits::ImagePixelSource for TwoByTwo {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                2,
                2,
                [255, 0, 0, 255].repeat(4),
            )))
        }
    }
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &margin_box,
        &PageBox::new(),
        Some(&TwoByTwo),
        &mut warnings,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(
        scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::Fill(_))),
        "the 2x image paints"
    );
}

#[test]
fn background_margin_box_origin_clip_and_unsupported_images() {
    let mut margin_box = fixed_margin_box();
    margin_box.background_layers = margin_box_image(VisualBox::ContentBox, VisualBox::PaddingBox)
        .into_iter()
        .collect();
    assert!(!margin_box.background_layers.is_empty());
    let border = Some(raikiri_dom::MarginBoxBorder::new(4.0, CssColor::BLACK));
    margin_box.borders = [border; 4];
    margin_box.padding = PaintInsets::new(2.0, 2.0, 2.0, 2.0);
    struct RedPixels;
    impl raikiri_traits::ImagePixelSource for RedPixels {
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
    let source = RedPixels;
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &margin_box,
        &PageBox::new(),
        Some(&source),
        &mut warnings,
    );
    assert!(warnings.is_empty());
    let fills = scene
        .commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::Fill(_)))
        .count();
    // The background color, at least one image tile and four border sides.
    assert!(fills >= 6, "{fills} fills");

    let mut unsupported = fixed_margin_box();
    unsupported.background_layers = margin_box_image(VisualBox::BorderBox, VisualBox::Text)
        .into_iter()
        .collect();
    let mut unsupported_scene = Scene::new();
    let mut unsupported_warnings = Vec::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut unsupported_scene,
        &unsupported,
        &PageBox::new(),
        Some(&source),
        &mut unsupported_warnings,
    );
    assert!(!unsupported_warnings.is_empty());
}

#[test]
fn margin_box_edges_land_on_whole_pixels() {
    let mut margin_box = raikiri_dom::MarginBox::new(
        raikiri_style::PageMarginBoxSlot::TopCenter,
        PaintRect::new(34.5, 34.5, 31.0, 31.0),
    );
    margin_box.background_color = Some(CssColor::BLACK);
    margin_box.borders = [Some(raikiri_dom::MarginBoxBorder::new(3.0, CssColor::BLACK)); 4];
    let mut scene = Scene::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &margin_box,
        &PageBox::new(),
        None,
        &mut Vec::new(),
    );
    let fills: Vec<kurbo::Rect> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) => Some(kurbo::Shape::bounding_box(&fill.shape)),
            _ => None,
        })
        .collect();
    // The background, then the top, right, bottom and left strips.
    assert_eq!(
        fills,
        [
            kurbo::Rect::new(35.0, 35.0, 66.0, 66.0),
            kurbo::Rect::new(35.0, 35.0, 66.0, 38.0),
            kurbo::Rect::new(63.0, 35.0, 66.0, 66.0),
            kurbo::Rect::new(35.0, 63.0, 66.0, 66.0),
            kurbo::Rect::new(35.0, 35.0, 38.0, 66.0),
        ]
    );

    // An edge below the half pixel rounds down, and each edge rounds on its
    // own, so the size follows the rounded edges.
    let mut below = raikiri_dom::MarginBox::new(
        raikiri_style::PageMarginBoxSlot::TopCenter,
        PaintRect::new(10.4, 20.4, 30.2, 10.2),
    );
    below.background_color = Some(CssColor::BLACK);
    let mut below_scene = Scene::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut below_scene,
        &below,
        &PageBox::new(),
        None,
        &mut Vec::new(),
    );
    let fill = below_scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => Some(kurbo::Shape::bounding_box(&fill.shape)),
            _ => None,
        })
        .expect("the color is painted");
    assert_eq!(fill, kurbo::Rect::new(10.0, 20.0, 41.0, 31.0));
}

#[test]
fn margin_box_color_is_clipped_by_the_bottom_layer() {
    let mut margin_box = fixed_margin_box();
    margin_box.borders = [Some(raikiri_dom::MarginBoxBorder::new(4.0, CssColor::BLACK)); 4];
    margin_box.padding = PaintInsets::new(2.0, 2.0, 2.0, 2.0);
    margin_box.background_clip = VisualBox::ContentBox;
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &margin_box,
        &PageBox::new(),
        None,
        &mut warnings,
    );
    assert!(warnings.is_empty());
    let color = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => Some(kurbo::Shape::bounding_box(&fill.shape)),
            _ => None,
        })
        .expect("the color is painted");
    assert_eq!(color, kurbo::Rect::new(6.0, 6.0, 94.0, 44.0));

    // A clip that leaves no area paints no color.
    let mut empty = fixed_margin_box();
    empty.padding = PaintInsets::new(30.0, 30.0, 30.0, 30.0);
    empty.background_clip = VisualBox::ContentBox;
    let mut empty_scene = Scene::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut empty_scene,
        &empty,
        &PageBox::new(),
        None,
        &mut Vec::new(),
    );
    assert_eq!(background_fill_count(&empty_scene), 0);

    // A border-area clip paints the color in the border ring only.
    let mut ring = fixed_margin_box();
    ring.borders = [Some(raikiri_dom::MarginBoxBorder::new(4.0, CssColor::BLACK)); 4];
    ring.background_clip = VisualBox::BorderArea;
    let mut ring_scene = Scene::new();
    let mut ring_warnings = Vec::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut ring_scene,
        &ring,
        &PageBox::new(),
        None,
        &mut ring_warnings,
    );
    assert!(ring_warnings.is_empty());
    let ring_fill = ring_scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => Some(fill),
            _ => None,
        })
        .expect("the ring is painted");
    assert_eq!(ring_fill.fill, Fill::EvenOdd);
    let even_odd = |shape: &kurbo::BezPath, point| kurbo::Shape::winding(shape, point) % 2 != 0;
    assert!(even_odd(&ring_fill.shape, Point::new(2.0, 2.0)));
    assert!(!even_odd(&ring_fill.shape, Point::new(50.0, 25.0)));
    // A box whose borders cover it fills the whole box.
    let mut solid = ring.clone();
    solid.borders = [Some(raikiri_dom::MarginBoxBorder::new(30.0, CssColor::BLACK)); 4];
    let mut solid_scene = Scene::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut solid_scene,
        &solid,
        &PageBox::new(),
        None,
        &mut Vec::new(),
    );
    let solid_fill = solid_scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => Some(fill),
            _ => None,
        })
        .expect("the box is painted");
    assert!(even_odd(&solid_fill.shape, Point::new(50.0, 25.0)));

    // An unsupported clip skips the color with a warning.
    let mut text = fixed_margin_box();
    text.background_clip = VisualBox::Text;
    let mut text_scene = Scene::new();
    let mut text_warnings = Vec::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut text_scene,
        &text,
        &PageBox::new(),
        None,
        &mut text_warnings,
    );
    assert_eq!(background_fill_count(&text_scene), 0);
    assert_eq!(text_warnings.len(), 1);
}

#[test]
fn margin_box_warns_about_layers_under_the_painted_ones() {
    let paint = |layer_count| {
        let mut margin_box = fixed_margin_box();
        margin_box.background_layer_count = layer_count;
        let mut warnings = Vec::new();
        paint_margin_box(
            &crate::walk::ImageBrushCache::default(),
            &mut Scene::new(),
            &margin_box,
            &PageBox::new(),
            None,
            &mut warnings,
        );
        warnings
    };
    assert!(paint(raikiri_style::MAX_PAINTED_BACKGROUND_LAYERS).is_empty());
    let warnings = paint(raikiri_style::MAX_PAINTED_BACKGROUND_LAYERS + 1);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].details.contains("65 background layers"));
}

#[test]
fn margin_box_without_area_paints_nothing() {
    let mut margin_box = fixed_margin_box();
    margin_box.rect = PaintRect::new(0.0, 0.0, 0.0, 50.0);
    let mut scene = Scene::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &margin_box,
        &PageBox::new(),
        None,
        &mut Vec::new(),
    );
    assert!(scene.commands.is_empty());
}

/// A source holding a 2x2 red image under every URL.
struct RedMarginPixels;

impl ImagePixelSource for RedMarginPixels {
    fn get_decoded(&self, _: &url::Url) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
        Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
            2,
            2,
            [255, 0, 0, 255].repeat(4),
        )))
    }
}

fn margin_box_with_content_image(rect: PaintRect) -> raikiri_dom::MarginBox {
    let mut margin_box = fixed_margin_box();
    margin_box.background_color = None;
    margin_box.content_images = vec![raikiri_dom::MarginBoxContentImage::new(
        "https://example.com/a.png",
        rect,
    )];
    margin_box
}

#[test]
fn lime_margin_box_background_placeholder_fills_the_box() {
    let mut margin_box = fixed_margin_box();
    margin_box.background_color = None;
    margin_box.lime_background = true;
    let mut scene = Scene::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &margin_box,
        &PageBox::new(),
        None,
        &mut Vec::new(),
    );
    let fills = scene
        .commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::Fill(_)))
        .count();
    assert_eq!(fills, 1, "the lime background");
}

#[test]
fn margin_box_content_images_are_drawn_where_the_layout_placed_them() {
    let margin_box = margin_box_with_content_image(PaintRect::new(10.0, 5.0, 50.0, 20.0));
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &margin_box,
        &PageBox::new(),
        Some(&RedMarginPixels),
        &mut warnings,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let [RenderCommand::Fill(fill)] = scene.commands.as_slice() else {
        panic!("one fill: {:?}", scene.commands);
    };
    // The 2x2 pixels are stretched over the 50x20 box of the image.
    let bounds = kurbo::Shape::bounding_box(&(fill.transform * &fill.shape));
    assert_eq!(bounds, kurbo::Rect::new(10.0, 5.0, 60.0, 25.0));
}

#[test]
fn margin_box_content_images_wait_for_a_pixel_source_and_warn_for_missing_pixels() {
    struct NoPixels;
    impl ImagePixelSource for NoPixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            None
        }
    }
    let margin_box = margin_box_with_content_image(PaintRect::new(10.0, 5.0, 50.0, 20.0));
    // Without a source, nothing is drawn and nothing is reported.
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &margin_box,
        &PageBox::new(),
        None,
        &mut warnings,
    );
    assert!(scene.commands.is_empty());
    assert!(warnings.is_empty());
    // A source that holds no pixels for the image is reported.
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &margin_box,
        &PageBox::new(),
        Some(&NoPixels),
        &mut warnings,
    );
    assert!(scene.commands.is_empty());
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].details.contains("content image"));
    // An image with no area, or a URL that names nothing, is skipped quietly.
    let mut empty = margin_box_with_content_image(PaintRect::new(10.0, 5.0, 0.0, 20.0));
    empty
        .content_images
        .push(raikiri_dom::MarginBoxContentImage::new(
            "#fragment",
            PaintRect::new(0.0, 0.0, 10.0, 10.0),
        ));
    let mut warnings = Vec::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &empty,
        &PageBox::new(),
        Some(&RedMarginPixels),
        &mut warnings,
    );
    assert!(scene.commands.is_empty());
    assert!(warnings.is_empty());
}

#[test]
fn margin_box_content_overflows_unless_overflow_clips() {
    let clip_bounds = |overflow_clip| {
        let mut margin_box = margin_box_with_content_image(PaintRect::new(10.0, 0.0, 200.0, 20.0));
        margin_box.overflow_clip = overflow_clip;
        let mut scene = Scene::new();
        paint_margin_box(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            &margin_box,
            &PageBox::new(),
            Some(&RedMarginPixels),
            &mut Vec::new(),
        );
        let pushes = scene
            .commands
            .iter()
            .filter_map(|command| match command {
                RenderCommand::PushClipLayer(clip) => Some(kurbo::Shape::bounding_box(&clip.clip)),
                _ => None,
            })
            .collect::<Vec<_>>();
        let pops = scene
            .commands
            .iter()
            .filter(|command| matches!(command, RenderCommand::PopLayer))
            .count();
        assert_eq!(pushes.len(), pops, "every clip is popped");
        assert_eq!(
            scene
                .commands
                .iter()
                .filter(|command| matches!(command, RenderCommand::Fill(_)))
                .count(),
            1,
            "the image is drawn either way"
        );
        pushes
    };

    // `overflow: visible` (no clip) draws the content past the box edge.
    assert!(clip_bounds(None).is_empty());

    let mut clip = raikiri_traits::PaintClip::new(PaintRect::new(2.0, 2.0, 96.0, 46.0));
    clip.clip_x = true;
    clip.clip_y = true;
    assert_eq!(
        clip_bounds(Some(clip)),
        [kurbo::Rect::new(2.0, 2.0, 98.0, 48.0)]
    );
}

#[test]
fn visible_margin_box_overflow_keeps_text_shadow_bounds() {
    let mut doc = engine_document();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let style = doc.append_element(Some(html), "style", Some("display:none"));
    doc.append_text(
        style,
        "@page { margin: 20px; @top-left-corner { content: 'abcdefghij'; \
           font-family: Ahem; font-size: 10px; width: 10px; height: 10px; \
           text-shadow: 30px 0 4px red } }",
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let page_box = PageBox::A4;
    let margin_box = raikiri_dom::page_margin_boxes(
        &doc,
        &cascade,
        &cascade.page,
        page_box,
        raikiri_dom::MarginBoxPageContext::new(0, 1, false),
    )
    .into_iter()
    .find(|margin_box| margin_box.slot == raikiri_style::PageMarginBoxSlot::TopLeftCorner)
    .expect("the top-left corner margin box");
    let text = margin_box.text.as_ref().expect("text");
    let (text_x, text_y) = text.origin();
    let text_bounds = Rect::new(
        f64::from(text_x),
        f64::from(text_y),
        f64::from(text_x + text.shaped().width()),
        f64::from(text_y + text.shaped().height()),
    );
    assert!(
        text_bounds.width() > f64::from(margin_box.rect.width),
        "the unbreakable text overflows the 10px box: {text_bounds:?} vs {:?}",
        margin_box.rect
    );

    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_margin_boxes_of_first_page(&mut scene, &doc, &cascade, page_box, &mut warnings);
    assert!(warnings.is_empty());
    assert!(
        !scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::PushClipLayer(_))),
        "overflow: visible must not clip to the margin box"
    );
    let furthest_text_glyph_x = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::GlyphRun(run)
                if run.brush == anyrender::Paint::Solid(Color::from_rgba8(0, 0, 0, 255)) =>
            {
                run.glyphs
                    .iter()
                    .map(|glyph| run.transform.translation().x + f64::from(glyph.x))
                    .max_by(f64::total_cmp)
            }
            _ => None,
        })
        .max_by(f64::total_cmp)
        .expect("text glyphs");
    assert!(
        furthest_text_glyph_x > f64::from(margin_box.rect.x + margin_box.rect.width),
        "unclipped text glyphs should extend beyond the box: x={furthest_text_glyph_x}, box={:?}",
        margin_box.rect
    );

    let shadow_layer = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::PushLayer(layer) if layer.filter.is_some() => {
                Some(kurbo::Shape::bounding_box(&layer.clip))
            }
            _ => None,
        })
        .expect("the blurred text shadow layer");
    let expected_right = text_bounds.x1 + 30.0 + 12.0;
    assert!(
        shadow_layer.x1 >= expected_right,
        "shadow layer must include overflowing text and blur: {shadow_layer:?}, expected right >= {expected_right}"
    );
}

#[test]
fn aligned_margin_box_text_shadows_include_positioned_glyphs() {
    let mut doc = engine_document();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let style = doc.append_element(Some(html), "style", Some("display:none"));
    doc.append_text(
        style,
        "@page { margin: 20px; @top-center { content: 'a'; \
           font-family: Ahem; font-size: 10px; width: 100px; height: 10px; \
           text-align: right; text-shadow: 0 0 4px red } }",
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let page_box = PageBox::A4;
    let margin_box = raikiri_dom::page_margin_boxes(
        &doc,
        &cascade,
        &cascade.page,
        page_box,
        raikiri_dom::MarginBoxPageContext::new(0, 1, false),
    )
    .into_iter()
    .find(|margin_box| margin_box.slot == raikiri_style::PageMarginBoxSlot::TopCenter)
    .expect("the top-center margin box");
    let text = margin_box.text.as_ref().expect("text");
    assert!(text.shaped().container().width > text.shaped().width());

    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_margin_boxes_of_first_page(&mut scene, &doc, &cascade, page_box, &mut warnings);
    assert!(warnings.is_empty());

    let glyph_x = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::GlyphRun(run)
                if run.brush == anyrender::Paint::Solid(Color::from_rgba8(0, 0, 0, 255)) =>
            {
                run.glyphs
                    .first()
                    .map(|glyph| run.transform.translation().x + f64::from(glyph.x))
            }
            _ => None,
        })
        .expect("text glyph");
    let shadow_layer = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::PushLayer(layer) if layer.filter.is_some() => {
                Some(kurbo::Shape::bounding_box(&layer.clip))
            }
            _ => None,
        })
        .expect("the blurred text shadow layer");
    let expected_right = glyph_x + f64::from(text.shaped().width()) + 12.0;
    assert!(
        shadow_layer.x1 >= expected_right,
        "shadow layer must include right-aligned glyphs and blur: {shadow_layer:?}, expected right >= {expected_right}"
    );
}

#[test]
fn background_tiling_edge_cases_cover_defensive_branches() {
    let decoded = raikiri_traits::DecodedImage::new(1, 1, vec![255, 0, 0, 255]);
    let (position, repeat) = background_repeat_fixture("repeat", "0px 0px");
    // Non-finite positioning with finite painting skips without crashing.
    let mut nonfinite = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut nonfinite,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(f64::INFINITY, 0.0, f64::INFINITY + 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        20.0,
        10.0,
        &position,
        &repeat,
        None,
    );
    assert_eq!(background_fill_count(&nonfinite), 0);
    // Finite positioning with non-finite painting skips without crashing.
    let mut nonfinite_paint = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut nonfinite_paint,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, f64::INFINITY, 50.0),
        20.0,
        10.0,
        &position,
        &repeat,
        None,
    );
    assert_eq!(background_fill_count(&nonfinite_paint), 0);
    // Round with zero positioning width keeps the natural tile width on that
    // axis, which still repeats across the 100px painting area (5 columns),
    // while the other axis rounds (50/10 = 5 rows).
    let (round_position, round) = background_repeat_fixture("round", "0px 0px");
    let mut zero_round = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut zero_round,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 0.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        20.0,
        10.0,
        &round_position,
        &round,
        None,
    );
    assert_eq!(background_fill_origins(&zero_round).len(), 25);
    // Space with zero positioning width falls back to a single tile on that axis.
    let (zero_space_position, zero_space) = background_repeat_fixture("space", "0px 0px");
    let mut zero_space_scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut zero_space_scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 0.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        20.0,
        10.0,
        &zero_space_position,
        &zero_space,
        None,
    );
    assert_eq!(background_fill_count(&zero_space_scene), 5);
    // Tiny tiles hitting the repeat fan-out bound skip without allocating.
    let mut tiny = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut tiny,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        0.001,
        0.001,
        &position,
        &repeat,
        None,
    );
    assert_eq!(background_fill_count(&tiny), 0);
}

#[test]
fn background_canvas_empty_painting() {
    // An empty canvas area skips silently.
    struct RedPixels;
    impl raikiri_traits::ImagePixelSource for RedPixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                2,
                2,
                vec![
                    255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255,
                ],
            )))
        }
    }
    let source = RedPixels;
    let (document, cascade) = canvas_fixture(
        Some("@page { margin: 5px; }"),
        Some("background-image: url('https://example.test/red.png'); border: 20px solid black;"),
    );
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_canvas_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &document,
        &cascade,
        &CanvasArea::new(
            kurbo::Rect::new(0.0, 0.0, 0.0, 10.0),
            kurbo::Rect::new(0.0, 0.0, 0.0, 10.0),
            None,
        ),
        Some(&source),
        &mut warnings,
    );
    assert_eq!(background_fill_count(&scene), 0);
}

#[test]
fn background_space_tiny_tiles_fall_back_to_single_without_allocating() {
    let decoded = raikiri_traits::DecodedImage::new(1, 1, vec![255, 0, 0, 255]);
    let (position, space) = background_repeat_fixture("space", "0px 0px");
    let mut scene = Scene::new();
    paint_background_image(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &std::sync::Arc::new(decoded.clone()),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
        0.001,
        0.001,
        &position,
        &space,
        None,
    );
    assert_eq!(background_fill_count(&scene), 1);
}

#[test]
fn overflow_clips_to_padding_edges_inside_the_border() {
    for overflow in ["hidden", "clip", "scroll", "auto"] {
        let scene = transform_markup_scene(&format!(
            "<body style='margin:0'><div style='position:absolute;left:10px;top:20px;width:100px;height:50px;padding:10px;border:5px solid red;overflow:{overflow}'><div style='width:10px;height:10px;background:green'></div></div>",
        ));
        let clips: Vec<_> = scene
            .commands
            .iter()
            .filter_map(|command| match command {
                RenderCommand::PushClipLayer(clip) => Some(kurbo::Shape::bounding_box(&clip.clip)),
                _ => None,
            })
            .collect();
        assert!(
            clips.contains(&Rect::new(15.0, 25.0, 135.0, 95.0)),
            "{overflow}: {clips:?}"
        );
    }
}

#[test]
fn overflow_hidden_preserves_descendant_ink_in_padding() {
    let scene = transform_markup_scene(
        "<body style='margin:0'><div style='position:absolute;left:10px;top:20px;width:100px;height:50px;padding:10px;border:5px solid red;overflow:hidden'><div style='margin-left:-10px;margin-top:-10px;width:120px;height:70px;background:green'></div></div>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        160,
        120,
    );
    for (x, y) in [(16, 26), (134, 26), (16, 94), (134, 94)] {
        let offset = (y * 160 + x) * 4;
        assert_eq!(
            &rgba[offset..offset + 4],
            &[0, 128, 0, 255],
            "padding at ({x}, {y})"
        );
    }
    for (x, y) in [(12, 26), (137, 26), (16, 22), (16, 97)] {
        let offset = (y * 160 + x) * 4;
        assert_eq!(
            &rgba[offset..offset + 4],
            &[255, 0, 0, 255],
            "border at ({x}, {y})"
        );
    }
}

#[test]
fn elliptical_overflow_clips_descendants_without_an_own_background() {
    for (radius, inside) in [("30px / 15px", (8, 8)), ("50% / 25%", (25, 8))] {
        let scene = transform_markup_scene(&format!(
            "<body style='margin:0'><div style='position:absolute;left:0;top:0;width:100px;height:50px;overflow:hidden;border-radius:{radius}'><div style='width:100px;height:50px;background:green'></div></div></body>"
        ));
        let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |out| out.append_scene(scene, Affine::IDENTITY),
            100,
            50,
        );
        let outside = (2 * 100 + 8) * 4;
        assert_eq!(
            &rgba[outside..outside + 4],
            &[255, 255, 255, 255],
            "{radius}"
        );
        let offset = (inside.1 * 100 + inside.0) * 4;
        assert_eq!(&rgba[offset..offset + 4], &[0, 128, 0, 255], "{radius}");
    }
}

#[test]
fn elliptical_border_ring_has_independent_outer_and_inner_axes() {
    let scene = transform_markup_scene(
        "<body style='margin:0'><div style='position:absolute;left:0;top:0;box-sizing:border-box;width:100px;height:50px;border:4px solid red;border-radius:30px / 15px'></div></body>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        50,
    );
    assert_eq!(
        &rgba[(4 * 100 + 15) * 4..(4 * 100 + 15) * 4 + 4],
        &[255, 0, 0, 255]
    );
    for (x, y) in [(8, 2), (30, 15)] {
        let offset = (y * 100 + x) * 4;
        assert_eq!(&rgba[offset..offset + 4], &[255, 255, 255, 255]);
    }
}

#[test]
fn overflow_hidden_clip_edges_round_to_the_nearest_pixel() {
    // Chromium moves every edge of an overflow clip to the nearest pixel, and
    // a descendant background snaps the same way, so the two agree on the
    // pixels: the background is neither antialias-cut nor clipped short.
    let scene = transform_markup_scene(
        "<body style='margin:0'><div style='position:absolute;left:10.4px;top:20.6px;width:100px;height:50px;overflow:hidden'><div style='width:10px;height:10px;background:green'></div></div>",
    );
    let bounds = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            anyrender::recording::RenderCommand::PushClipLayer(clip) => {
                Some(kurbo::Shape::bounding_box(&clip.clip))
            }
            _ => None,
        })
        .find(|bounds| (bounds.x0 - 10.0).abs() < 1e-5)
        .expect("overflow clip with rounded min edge must exist");
    assert!(
        (bounds.x0 - 10.0).abs() < 1e-5,
        "min x rounds to the nearest pixel {bounds:?}"
    );
    assert!(
        (bounds.y0 - 21.0).abs() < 1e-5,
        "min y rounds to the nearest pixel {bounds:?}"
    );
    assert!(
        (bounds.x1 - 110.0).abs() < 1e-5,
        "max x rounds to the nearest pixel {bounds:?}"
    );
    assert!(
        (bounds.y1 - 71.0).abs() < 1e-5,
        "max y rounds to the nearest pixel {bounds:?}"
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        120,
        80,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 120 + x) * 4..(y * 120 + x) * 4 + 4];
    let green = [0, 128, 0, 255];
    let white = [255, 255, 255, 255];
    for (x, y) in [(10, 21), (19, 21), (10, 30), (19, 30)] {
        assert_eq!(pixel(x, y), &green, "inside the child at ({x}, {y})");
    }
    for (x, y) in [(9, 21), (20, 21), (10, 20), (10, 31)] {
        assert_eq!(pixel(x, y), &white, "outside the child at ({x}, {y})");
    }
}

fn engine_document() -> Document {
    let mut doc = Document::new();
    let dir = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../raikiri-dom/tests/data/text-autospace"
    ));
    let collection = raikiri_dom::build_wpt_font_collection(dir).expect("the Ahem layer");
    doc.set_font_collection_with_limits(collection, shodo::limits::Limits::default());
    doc
}

#[test]
fn a_vertical_margin_box_is_drawn_down_its_column() {
    let mut doc = engine_document();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let style = doc.append_element(Some(html), "style", Some("display:none"));
    doc.append_text(
        style,
        "@page { margin: 40px; @top-left { content: 'abc'; font-family: Ahem; \
           font-size: 10px; writing-mode: vertical-rl } }",
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_margin_boxes_of_first_page(&mut scene, &doc, &cascade, PageBox::A4, &mut warnings);
    assert!(warnings.is_empty());
    let glyphs: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::GlyphRun(run) => Some(run.glyphs.iter().map(|g| (g.x, g.y))),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(glyphs.len(), 3);
    assert_eq!(glyphs[0].0, glyphs[1].0);
    assert_eq!(glyphs[1].1 - glyphs[0].1, 10.0);
}

#[test]
fn margin_box_text_shadows_are_drawn_below_the_text() {
    let mut doc = engine_document();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let style = doc.append_element(Some(html), "style", Some("display:none"));
    doc.append_text(
        style,
        "@page { margin: 40px; @top-left { content: 'a'; font-family: Ahem; \
           font-size: 10px; color: black; text-shadow: 2px 3px red, 1px 1px 4px blue } }",
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_margin_boxes_of_first_page(&mut scene, &doc, &cascade, PageBox::A4, &mut warnings);
    assert!(warnings.is_empty());
    let runs: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::GlyphRun(run) => Some((
                run.transform.translation()
                    + kurbo::Vec2::new(f64::from(run.glyphs[0].x), f64::from(run.glyphs[0].y)),
                run.brush.clone(),
            )),
            _ => None,
        })
        .collect();
    let brushes: Vec<_> = runs.iter().map(|(_, brush)| brush.clone()).collect();
    assert_eq!(
        brushes,
        [
            anyrender::Paint::Solid(Color::from_rgba8(0, 0, 255, 255)),
            anyrender::Paint::Solid(Color::from_rgba8(255, 0, 0, 255)),
            anyrender::Paint::Solid(Color::from_rgba8(0, 0, 0, 255)),
        ],
        "the last shadow first, the text on top"
    );
    let text = runs[2].0;
    assert_eq!(runs[1].0 - text, kurbo::Vec2::new(2.0, 3.0));
    assert_eq!(runs[0].0 - text, kurbo::Vec2::new(1.0, 1.0));
    let filters: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::PushLayer(layer) => layer.filter.as_deref().cloned(),
            _ => None,
        })
        .collect();
    assert_eq!(
        filters,
        [anyrender::filters::Filter::single(
            anyrender::filters::FilterEffect::blur(2.0)
        )],
        "only the blurred shadow uses a filter layer, with a standard deviation of half its radius"
    );
}

struct NoImages;
impl raikiri_traits::ImagePixelSource for NoImages {
    fn get_decoded(&self, _url: &url::Url) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
        None
    }
}

/// `(x, y)` of the first glyph of each margin box text, left to right, and
/// the number of engine results.
fn margin_box_glyph_ys() -> (Vec<(f64, f64)>, usize) {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let head = document.append_element(Some(html), "head", Some("display:none"));
    let style = document.append_element(Some(head), "style", None::<&str>);
    document.append_text(
        style,
        "@page { margin: 50px; \
           @top-left { content: 'a'; font-family: Ahem; font-size: 10px } \
           @top-right { content: 'a'; font-family: serif; font-size: 10px } }",
    );
    document.append_element(Some(html), "body", Some("display:block"));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let dir = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../raikiri-dom/tests/data/text-autospace"
    ));
    document.set_font_collection(raikiri_dom::build_wpt_font_collection(dir).expect("collection"));
    raikiri_dom::layout_single_page(&mut document, &cascade, PageBox::A4).expect("layout");
    let mut scene = Scene::new();
    crate::paint_single_page_with_images(&mut scene, &document, &cascade, PageBox::A4, &NoImages)
        .expect("paint succeeds");
    let mut out = Vec::new();
    for command in &scene.commands {
        if let RenderCommand::GlyphRun(run) = command {
            let origin = run.transform.translation();
            if let Some(glyph) = run.glyphs.first() {
                out.push((origin.x + f64::from(glyph.x), origin.y + f64::from(glyph.y)));
            }
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    (out, document.standalone_text_calls())
}

#[test]
fn engine_margin_boxes_do_not_add_the_ahem_baseline_correction() {
    let (boxes, _) = margin_box_glyph_ys();
    assert_eq!(boxes.len(), 2, "one glyph run per margin box: {boxes:?}");
    // Both boxes have the same height and the same resolved font, so the text
    // sits at the same y whatever the family was called.
    assert_eq!(boxes[0].1, boxes[1].1);
    // The boxes are 50px tall at the top of the page and centre their 10px
    // line, which starts at 20: the baseline is the Ahem ascent, 8, below it.
    assert_eq!(boxes[0].1, 28.0);
}

#[test]
fn margin_boxes_are_measured_and_drawn_by_the_engine() {
    // Two boxes, each measured once for its width (`margin_box_text_width`)
    // and drawn once: four results. The Ahem correction is decided with
    // `standalone_text_eligible`, which shapes nothing.
    let (_, calls) = margin_box_glyph_ys();
    assert_eq!(calls, 4);
}

#[test]
fn canvas_bitmap_paints_with_object_fit_fill() {
    let mut parsed = raikiri_html::parse(
        "<body style='margin:0'><canvas width='2' height='2' style='width:2px;height:2px'></canvas>".as_bytes(),
        &raikiri_html::ParseOptions::new(),
    )
    .unwrap();
    // Paint a red 2x2 bitmap.
    let canvas = {
        let mut stack = vec![parsed.dom.root_index()];
        let mut found = None;
        while let Some(id) = stack.pop() {
            if parsed.dom.is_canvas_element(id) {
                found = Some(id);
                break;
            }
            if let Some(node) = parsed.dom.get_node(id) {
                stack.extend(node.children.iter().rev().copied());
            }
        }
        found.expect("canvas element exists")
    };
    parsed
        .dom
        .canvas_fill_rect(canvas, 0, 0, 2, 2, [255, 0, 0, 255]);
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");
    let image = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) if matches!(fill.brush, anyrender::Paint::Image(_)) => {
                Some(fill)
            }
            _ => None,
        })
        .expect("canvas paints an image fill");
    // 2 source pixels map to 2 CSS pixels at the origin.
    assert_eq!(&image.transform.as_coeffs()[..4], &[1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn replaced_content_edges_move_to_the_nearest_device_pixel() {
    let unsnapped = ((10.4, 20.0), (7.3, 10.0));
    // A vector output has no device pixels to move to.
    assert_eq!(
        snap_replaced_content(unsnapped.0, unsnapped.1, None),
        unsnapped
    );
    // Each edge moves on its own: 10.4..30.4 to 10..30 and 7.3..17.3 to 7..17.
    let one = Some(DeviceGrid::uniform(1.0));
    assert_eq!(
        snap_replaced_content(unsnapped.0, unsnapped.1, one),
        ((10.0, 20.0), (7.0, 10.0))
    );
    // 7.6..17.6 rounds to 8..18, and a length that is not a whole number of
    // pixels changes with its edges: 7.6..17.2 gives 8..17.
    assert_eq!(
        snap_replaced_content((7.6, 20.0), (7.6, 9.6), one),
        ((8.0, 20.0), (8.0, 9.0))
    );
    // On a grid of two device pixels per CSS pixel the edges fall on halves.
    let two = Some(DeviceGrid::uniform(2.0));
    assert_eq!(
        snap_replaced_content((10.3, 20.0), (0.0, 1.0), two),
        ((10.5, 20.0), (0.0, 1.0))
    );
    // A span thinner than a device pixel stays where it is.
    assert_eq!(
        snap_replaced_content((5.2, 0.2), (5.2, 0.2), one),
        ((5.2, 0.2), (5.2, 0.2))
    );
}

/// The origin of the first image fill in `scene`, and its scale.
fn first_image_fill_placement(scene: &Scene) -> ([f64; 2], [f64; 2]) {
    let fill = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) if matches!(fill.brush, anyrender::Paint::Image(_)) => {
                Some(fill)
            }
            _ => None,
        })
        .expect("the content paints an image");
    let [scale_x, _, _, scale_y, x, y] = fill.transform.as_coeffs();
    ([x, y], [scale_x, scale_y])
}

#[test]
fn canvas_content_sits_on_whole_device_pixels_of_a_raster_output() {
    // A 16x8 bitmap in a 20x20 box with `object-fit: contain` is 20x10, and
    // `object-position: 50% 13%` puts it 1.3px below the top of the box.
    let bitmap = std::sync::Arc::new(raikiri_dom::CanvasBitmap::new(
        16,
        8,
        [255, 0, 0, 255].repeat(16 * 8),
    ));
    let (position, _) = background_repeat_fixture("no-repeat", "50% 13%");
    let border = bordered_sides(0.0, BorderStyle::None, BorderColor::CurrentColor);
    let padding = Edges {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    let place = |device_grid: Option<DeviceGrid>| {
        let mut scene = Scene::new();
        assert!(paint_canvas(
            &mut scene,
            &bitmap,
            20.0,
            20.0,
            8.0,
            8.0,
            &border,
            &padding,
            ObjectFit::Contain,
            &position,
            true,
            device_grid,
        ));
        first_image_fill_placement(&scene)
    };
    // The box starts at y = 8, so the image starts at 9.3 and ends at 19.3. A
    // raster output moves both edges to 9 and 19.
    let ([x, y], [scale_x, scale_y]) = place(Some(DeviceGrid::uniform(1.0)));
    assert_eq!((x, y), (8.0, 9.0));
    assert_eq!((scale_x, scale_y), (20.0 / 16.0, 10.0 / 8.0));
    let ([x, y], _) = place(None);
    assert_eq!(x, 8.0);
    assert!((y - 9.3).abs() < 1e-5, "{y}");
}

#[test]
fn image_content_sits_on_whole_device_pixels_of_a_raster_output() {
    struct Pixels;
    impl raikiri_traits::ImagePixelSource for Pixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                16,
                8,
                [255, 0, 0, 255].repeat(16 * 8),
            )))
        }
    }
    let url = url::Url::parse("https://example.test/red.png").unwrap();
    let (position, _) = background_repeat_fixture("no-repeat", "50% 13%");
    let border = bordered_sides(0.0, BorderStyle::None, BorderColor::CurrentColor);
    let padding = Edges {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    let place = |device_grid: Option<DeviceGrid>| {
        let mut scene = Scene::new();
        assert!(paint_image(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            &Pixels,
            &url,
            ImageIntrinsicSize::new(Some(16.0), Some(8.0), Some(2.0)),
            20.0,
            20.0,
            8.0,
            8.0,
            &border,
            &padding,
            ObjectFit::Contain,
            &position,
            true,
            device_grid,
            0,
            &mut Vec::new(),
        ));
        first_image_fill_placement(&scene)
    };
    let ([x, y], [scale_x, scale_y]) = place(Some(DeviceGrid::uniform(1.0)));
    assert_eq!((x, y), (8.0, 9.0));
    assert_eq!((scale_x, scale_y), (20.0 / 16.0, 10.0 / 8.0));
    let ([x, y], _) = place(None);
    assert_eq!(x, 8.0);
    assert!((y - 9.3).abs() < 1e-5, "{y}");
}

#[test]
fn paint_unmaterialized_large_canvas_without_image_pixels() {
    let mut parsed = raikiri_html::parse(
        "<body style='margin:0'><canvas width='3334' height='3000' style='width:2px;height:2px'></canvas>".as_bytes(),
        &raikiri_html::ParseOptions::new(),
    )
    .unwrap();
    let canvas = {
        let mut stack = vec![parsed.dom.root_index()];
        let mut found = None;
        while let Some(id) = stack.pop() {
            if parsed.dom.is_canvas_element(id) {
                found = Some(id);
                break;
            }
            if let Some(node) = parsed.dom.get_node(id) {
                stack.extend(node.children.iter().rev().copied());
            }
        }
        found.expect("canvas element exists")
    };
    assert!(parsed.dom.canvas_bitmap(canvas).is_none());

    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");

    assert!(scene.commands.iter().all(|command| {
        !matches!(command, RenderCommand::Fill(fill) if matches!(fill.brush, anyrender::Paint::Image(_)))
    }));
}

#[test]
fn canvas_overflow_visible_shows_bitmap_beyond_content_box() {
    // Mirrors overflow-canvas.html: 50x100 bitmap in a 25x50 content box with
    // object-fit none and overflow visible must show the full bitmap.
    let mut parsed = raikiri_html::parse(
        "<body style='margin:0'><canvas width='50' height='100' style='width:25px;height:50px;object-fit:none;object-position:0% 0%;overflow:visible'></canvas>".as_bytes(),
        &raikiri_html::ParseOptions::new(),
    )
    .unwrap();
    let canvas = {
        let mut stack = vec![parsed.dom.root_index()];
        let mut found = None;
        while let Some(id) = stack.pop() {
            if parsed.dom.is_canvas_element(id) {
                found = Some(id);
                break;
            }
            if let Some(node) = parsed.dom.get_node(id) {
                stack.extend(node.children.iter().rev().copied());
            }
        }
        found.expect("canvas element exists")
    };
    parsed
        .dom
        .canvas_fill_rect(canvas, 0, 0, 25, 50, [0, 0, 255, 255]);
    parsed
        .dom
        .canvas_fill_rect(canvas, 25, 0, 25, 50, [0, 128, 0, 255]);
    parsed
        .dom
        .canvas_fill_rect(canvas, 0, 50, 25, 50, [255, 0, 0, 255]);
    parsed
        .dom
        .canvas_fill_rect(canvas, 25, 50, 25, 50, [255, 255, 0, 255]);
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        150,
    );
    let px = |x: usize, y: usize| {
        let off = (y * 100 + x) * 4;
        [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
    };
    // Body has zero margin, so the canvas origin is the viewport origin.
    assert_eq!(px(0, 0), [0, 0, 255, 255], "blue quadrant at origin");
    assert_eq!(
        px(25, 0),
        [0, 128, 0, 255],
        "green overflow beyond 25px content width"
    );
    assert_eq!(
        px(0, 50),
        [255, 0, 0, 255],
        "red overflow beyond 50px content height"
    );
    assert_eq!(px(30, 60), [255, 255, 0, 255], "yellow overflow corner");
}

#[test]
fn canvas_blank_hidden_and_zero_sizes_paint_nothing() {
    // Blank (never painted) canvases stay transparent without raster pixel storage.
    let mut parsed = raikiri_html::parse(
        "<body style='margin:0'><canvas width='2' height='2' style='width:2px;height:2px'></canvas>".as_bytes(),
        &raikiri_html::ParseOptions::new(),
    )
    .unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");
    assert!(scene.commands.iter().all(|command| !matches!(
        command,
        RenderCommand::Fill(fill) if matches!(fill.brush, anyrender::Paint::Image(_))
    )));
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        10,
        10,
    );
    assert_eq!(&rgba[0..4], &[255, 255, 255, 255]);

    // Hidden canvas paints nothing visible but still counts as handled (no fallback).
    let mut parsed = raikiri_html::parse(
        "<body style='margin:0'><canvas width='2' height='2' style='width:2px;height:2px;visibility:hidden'></canvas>".as_bytes(),
        &raikiri_html::ParseOptions::new(),
    )
    .unwrap();
    let canvas = {
        let mut stack = vec![parsed.dom.root_index()];
        let mut found = None;
        while let Some(id) = stack.pop() {
            if parsed.dom.is_canvas_element(id) {
                found = Some(id);
                break;
            }
            if let Some(node) = parsed.dom.get_node(id) {
                stack.extend(node.children.iter().rev().copied());
            }
        }
        found.expect("canvas")
    };
    parsed
        .dom
        .canvas_fill_rect(canvas, 0, 0, 2, 2, [255, 0, 0, 255]);
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        10,
        10,
    );
    assert_eq!(&rgba[0..4], &[255, 255, 255, 255]);
}

#[test]
fn canvas_object_fit_variants_all_paint() {
    for fit in ["fill", "contain", "cover", "scale-down"] {
        let mut parsed = raikiri_html::parse(
            format!("<body style='margin:0'><canvas width='4' height='2' style='width:2px;height:2px;object-fit:{fit}'></canvas>").as_bytes(),
            &raikiri_html::ParseOptions::new(),
        )
        .unwrap();
        let canvas = {
            let mut stack = vec![parsed.dom.root_index()];
            let mut found = None;
            while let Some(id) = stack.pop() {
                if parsed.dom.is_canvas_element(id) {
                    found = Some(id);
                    break;
                }
                if let Some(node) = parsed.dom.get_node(id) {
                    stack.extend(node.children.iter().rev().copied());
                }
            }
            found.expect("canvas")
        };
        parsed
            .dom
            .canvas_fill_rect(canvas, 0, 0, 4, 2, [255, 0, 0, 255]);
        let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
        raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
        let mut scene = Scene::new();
        crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
            .expect("paint succeeds");
        assert!(
            scene.commands.iter().any(|command| matches!(
                command,
                RenderCommand::Fill(fill) if matches!(fill.brush, anyrender::Paint::Image(_))
            )),
            "object-fit:{fit} must paint an image"
        );
    }
}

#[test]
fn canvas_hidden_overflow_clips_to_content_box() {
    let mut parsed = raikiri_html::parse(
        "<body style='margin:0'><canvas width='4' height='4' style='width:2px;height:2px;object-fit:none;object-position:0% 0%;overflow:hidden'></canvas>".as_bytes(),
        &raikiri_html::ParseOptions::new(),
    )
    .unwrap();
    let canvas = {
        let mut stack = vec![parsed.dom.root_index()];
        let mut found = None;
        while let Some(id) = stack.pop() {
            if parsed.dom.is_canvas_element(id) {
                found = Some(id);
                break;
            }
            if let Some(node) = parsed.dom.get_node(id) {
                stack.extend(node.children.iter().rev().copied());
            }
        }
        found.expect("canvas")
    };
    parsed
        .dom
        .canvas_fill_rect(canvas, 0, 0, 4, 4, [255, 0, 0, 255]);
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        10,
        10,
    );
    // Content box is 2x2 at origin; overflow hidden clips the 4x4 bitmap.
    assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
    assert_eq!(&rgba[12..16], &[255, 255, 255, 255]);
}

#[test]
fn canvas_zero_bitmap_size_paints_nothing() {
    let mut parsed = raikiri_html::parse(
        "<body style='margin:0'><canvas width='0' height='0' style='width:2px;height:2px'></canvas>".as_bytes(),
        &raikiri_html::ParseOptions::new(),
    )
    .unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");
    // Zero-size bitmap paints nothing but does not fall back to image error paths.
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        10,
        10,
    );
    assert_eq!(&rgba[0..4], &[255, 255, 255, 255]);
}

#[test]
fn conic_css_color_to_dynamic_preserves_srgb_channels() {
    let dynamic = css_color_to_dynamic(CssColor {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    });
    let back = dynamic.to_alpha_color::<peniko::color::Srgb>();
    assert!((back.components[0] - 1.0).abs() < 0.01);
    assert!(back.components[1].abs() < 0.01);
    assert!(back.components[2].abs() < 0.01);
    assert!((back.components[3] - 1.0).abs() < 0.01);
}

#[test]
fn conic_interpolation_tag_covers_all_parser_spaces() {
    use raikiri_style::property::{HueInterpolationMethod, MixColorSpace};
    assert_eq!(
        conic_interpolation_tag(MixColorSpace::Srgb),
        peniko::color::ColorSpaceTag::Srgb
    );
    assert_eq!(
        conic_interpolation_tag(MixColorSpace::SrgbLinear),
        peniko::color::ColorSpaceTag::LinearSrgb
    );
    assert_eq!(
        conic_interpolation_tag(MixColorSpace::Lab),
        peniko::color::ColorSpaceTag::Lab
    );
    assert_eq!(
        conic_interpolation_tag(MixColorSpace::Lch),
        peniko::color::ColorSpaceTag::Lch
    );
    assert_eq!(
        conic_interpolation_tag(MixColorSpace::Oklab),
        peniko::color::ColorSpaceTag::Oklab
    );
    assert_eq!(
        conic_interpolation_tag(MixColorSpace::Oklch),
        peniko::color::ColorSpaceTag::Oklch
    );
    assert_eq!(
        conic_hue_direction(HueInterpolationMethod::Shorter),
        peniko::color::HueDirection::Shorter
    );
    assert_eq!(
        conic_hue_direction(HueInterpolationMethod::Longer),
        peniko::color::HueDirection::Longer
    );
    assert_eq!(
        conic_hue_direction(HueInterpolationMethod::Increasing),
        peniko::color::HueDirection::Increasing
    );
    assert_eq!(
        conic_hue_direction(HueInterpolationMethod::Decreasing),
        peniko::color::HueDirection::Decreasing
    );
}

#[test]
fn conic_angular_offsets_cover_missing_angle_and_percent() {
    use raikiri_style::property::AnglePercentage;
    assert_eq!(angular_stop_offset(None), None);
    assert_eq!(
        angular_stop_offset(Some(AnglePercentage::Percent(25.0))),
        Some(0.25)
    );
    let mut document = Document::new();
    let id = document.append_element(
        Some(document.root_index()),
        "div",
        Some("background-image: conic-gradient(red 45deg, blue)"),
    );
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let conic = conic_of(&cascade.computed[id].background_layers()[0].image);
    let first = angular_stop_offset(conic.stops[0].position);
    assert!(first.is_some_and(|v| (v - 0.125).abs() < 0.001));
}

#[test]
fn conic_fixup_covers_empty_first_last_interior_and_clamp() {
    assert!(fixup_stop_offsets(&[]).is_empty());
    assert_eq!(fixup_stop_offsets(&[None, None]), vec![0.0, 1.0]);
    assert_eq!(fixup_stop_offsets(&[Some(0.2), None]), vec![0.2, 1.0]);
    assert_eq!(fixup_stop_offsets(&[None, Some(0.8)]), vec![0.0, 0.8]);
    assert_eq!(
        fixup_stop_offsets(&[Some(0.0), None, None, Some(1.0)]),
        vec![0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0]
    );
    assert_eq!(fixup_stop_offsets(&[Some(0.8), Some(0.2)]), vec![0.8, 0.8]);
    // The first stop is placed at 0 before a later negative stop is moved up
    // to it, so the stop between that one and 0.3 lands halfway.
    assert_eq!(
        fixup_stop_offsets(&[None, Some(-0.5), None, Some(0.3)]),
        vec![0.0, 0.0, 0.15, 0.3]
    );
}

#[test]
fn conic_axis_center_covers_start_end_px_and_percent() {
    use raikiri_style::property::{CssPositionOffset, Length};
    assert_eq!(
        conic_axis_center(&CssPositionOffset::Start(Length::Px(10.0)), 0.0, 200.0),
        10.0
    );
    assert_eq!(
        conic_axis_center(&CssPositionOffset::Start(Length::Percent(25.0)), 0.0, 200.0),
        50.0
    );
    assert_eq!(
        conic_axis_center(&CssPositionOffset::End(Length::Px(10.0)), 0.0, 200.0),
        190.0
    );
    assert_eq!(
        conic_axis_center(&CssPositionOffset::End(Length::Percent(25.0)), 0.0, 200.0),
        150.0
    );
    // A calc() is measured from the start edge.
    let calc = raikiri_style::property::CalcLengthPercentage {
        percent: 50.0,
        px: -10.0,
    };
    assert_eq!(
        conic_axis_center(&CssPositionOffset::Calc(calc), 100.0, 300.0),
        190.0
    );
    // A percentage comparison reads the percentage for a positioning area
    // that is never negative, whichever way the other sign would go.
    let compared = raikiri_style::property::ComparedPercentage {
        non_negative: 25.0,
        negative: 75.0,
    };
    assert_eq!(
        conic_axis_center(&CssPositionOffset::Compared(compared), 100.0, 300.0),
        150.0
    );
}

#[test]
fn conic_center_and_sweep_cover_pinned_quadrants() {
    let mut document = Document::new();
    let center_id = document.append_element(
        Some(document.root_index()),
        "div",
        Some("background-image: conic-gradient(at 25% 25%, red 0 25%, green 25% 50%, blue 50% 75%, black 75% 100%)"),
    );
    let angle_id = document.append_element(
        Some(document.root_index()),
        "div",
        Some("background-image: conic-gradient(from 90deg, red 0 25%, green 25% 50%, blue 50% 75%, black 75% 100%)"),
    );
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let center_conic = conic_of(&cascade.computed[center_id].background_layers()[0].image);
    assert_eq!(center_conic.stops.len(), 8);
    let positioning = kurbo::Rect::new(0.0, 0.0, 200.0, 200.0);
    let center = conic_center(&center_conic.position, positioning);
    assert!((center.x - 50.0).abs() < 0.01);
    assert!((center.y - 50.0).abs() < 0.01);
    let current = CssColor {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    let Some(gradient::GradientFill::Brush(gradient, _)) =
        conic_to_peniko(&ImageBrushCache::default(), &center_conic, center, current)
    else {
        panic!("expected a sweep brush");
    };
    assert_eq!(gradient.stops.len(), 8);
    let angle_conic = conic_of(&cascade.computed[angle_id].background_layers()[0].image);
    let default_center = conic_center(&angle_conic.position, positioning);
    assert!((default_center.x - 100.0).abs() < 0.01);
    assert!((default_center.y - 100.0).abs() < 0.01);
    let Some(gradient::GradientFill::Brush(angle_gradient, _)) = conic_to_peniko(
        &ImageBrushCache::default(),
        &angle_conic,
        default_center,
        current,
    ) else {
        panic!("expected a sweep brush");
    };
    assert_eq!(angle_gradient.stops.len(), 8);
}

#[test]
fn conic_paint_covers_empty_and_square_boxes() {
    let mut document = Document::new();
    let square_id = document.append_element(
        Some(document.root_index()),
        "div",
        Some("background-image: conic-gradient(red 0 25%, green 25% 50%, blue 50% 75%, black 75% 100%)"),
    );
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let square = conic_of(&cascade.computed[square_id].background_layers()[0].image);
    let current = CssColor {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    let mut scene = Scene::new();
    let positioning = kurbo::Rect::new(0.0, 0.0, 200.0, 200.0);
    let painting = kurbo::Rect::new(0.0, 0.0, 200.0, 200.0);
    paint_conic_gradient(
        &ImageBrushCache::default(),
        &mut scene,
        &square,
        positioning,
        painting,
        current,
    );
    assert!(!scene.commands.is_empty());
    let before = scene.commands.len();
    paint_conic_gradient(
        &ImageBrushCache::default(),
        &mut scene,
        &square,
        kurbo::Rect::new(0.0, 0.0, 0.0, 0.0),
        painting,
        current,
    );
    assert_eq!(scene.commands.len(), before);
}

#[test]
fn conic_background_element_paint_covers_opaque_and_transparent_bases() {
    let mut document = Document::new();
    let conic_id = document.append_element(
        Some(document.root_index()),
        "div",
        Some("background-image: conic-gradient(red 0 25%, green 25% 50%, blue 50% 75%, black 75% 100%)"),
    );
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let bg_image = cascade.computed[conic_id].background_layers()[0]
        .image
        .clone();
    let border = raikiri_style::property::Sides {
        top: resolve_border(
            Border::new(),
            ComputedLength(16.0),
            None,
            &ResolveContext::new(ComputedLength(16.0)),
        ),
        right: resolve_border(
            Border::new(),
            ComputedLength(16.0),
            None,
            &ResolveContext::new(ComputedLength(16.0)),
        ),
        bottom: resolve_border(
            Border::new(),
            ComputedLength(16.0),
            None,
            &ResolveContext::new(ComputedLength(16.0)),
        ),
        left: resolve_border(
            Border::new(),
            ComputedLength(16.0),
            None,
            &ResolveContext::new(ComputedLength(16.0)),
        ),
    };
    let padding = Edges {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    let current = CssColor {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_element_background(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        200.0,
        200.0,
        0.0,
        0.0,
        CssColor {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        },
        &[{
            let mut layer = raikiri_style::ComputedBackgroundLayer::initial();
            layer.image = bg_image.clone();
            layer.clip = raikiri_style::property::VisualBox::BorderBox;
            layer
        }],
        current,
        &ComputedBorderRadius::all(ComputedLength(0.0)),
        &border,
        &padding,
        BackgroundEnv::default(),
        None,
        &mut warnings,
    );
    assert!(!scene.commands.is_empty());
    let mut transparent_scene = Scene::new();
    let mut transparent_warnings = Vec::new();
    paint_element_background(
        &crate::walk::ImageBrushCache::default(),
        &mut transparent_scene,
        200.0,
        200.0,
        0.0,
        0.0,
        CssColor::TRANSPARENT,
        &[{
            let mut layer = raikiri_style::ComputedBackgroundLayer::initial();
            layer.image = bg_image.clone();
            layer.clip = raikiri_style::property::VisualBox::BorderBox;
            layer
        }],
        current,
        &ComputedBorderRadius::all(ComputedLength(0.0)),
        &border,
        &padding,
        BackgroundEnv::default(),
        None,
        &mut transparent_warnings,
    );
    assert!(!transparent_scene.commands.is_empty());
}

const FONT_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../raikiri-dom/tests/data/text-autospace"
);

/// Lay out and record a document with generated content. The engine's
/// layer holds Ahem.
fn generated_scene(
    css: &str,
    build: impl FnOnce(&mut Document, usize),
) -> (Document, CascadeResult, Scene, usize) {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let head = document.append_element(Some(html), "head", Some("display:none"));
    let style = document.append_element(Some(head), "style", None::<&str>);
    document.append_text(style, css);
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let div = document.append_element(
        Some(body),
        "div",
        Some("display:block;font-family:Ahem;font-size:10px;line-height:10px"),
    );
    build(&mut document, div);
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let dir = std::path::Path::new(FONT_DIR);
    document.set_font_collection(raikiri_dom::build_wpt_font_collection(dir).expect("collection"));
    raikiri_dom::layout_single_page(&mut document, &cascade, PageBox::A4).expect("layout");
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &document, &cascade, PageBox::A4).expect("paint succeeds");
    (document, cascade, scene, div)
}

fn glyph_xs(scene: &Scene) -> Vec<f64> {
    let mut xs = Vec::new();
    for command in &scene.commands {
        if let RenderCommand::GlyphRun(run) = command {
            let origin = run.transform.translation();
            xs.extend(run.glyphs.iter().map(|g| origin.x + f64::from(g.x)));
        }
    }
    xs.sort_by(f64::total_cmp);
    xs
}

#[test]
fn the_text_after_a_generated_before_starts_after_its_advance() {
    // "AB " is 30px with its trailing space, so BODY starts at x = 30.
    let (document, _, scene, _) =
        generated_scene(r#"div::before { content: "AB " }"#, |doc, div| {
            doc.append_text(div, "BODY");
        });
    assert_eq!(glyph_xs(&scene), [0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0]);
    // The generated text is laid out in the div's paragraph, not drawn as a
    // separately shaped overlay.
    assert_eq!(document.standalone_text_calls(), 0);
}

#[test]
fn a_generated_run_is_measured_with_the_document_font() {
    let (document, cascade, _, div) = generated_scene(
        // Out-of-flow pseudo-elements of a multi-column container stay
        // overlays measured by the painter.
        r#"div { column-count: 2 } div::before { content: "A"; position: absolute } div::after { content: "B "; position: fixed }"#,
        |doc, div| {
            doc.append_text(div, "x");
        },
    );
    let snapshots = raikiri_dom::CompactCounterSnapshots::default();
    let height = generated_pseudo_text_height(
        &document,
        &cascade,
        div,
        raikiri_style::PseudoElem::Before,
        &snapshots,
    );
    let advance = generated_pseudo_text_advance(
        &document,
        &cascade,
        div,
        raikiri_style::PseudoElem::After,
        &snapshots,
    );
    assert_eq!(height, 10.0);
    assert_eq!(advance, 20.0);
    // Elsewhere layout gives them boxes of their own, which paint their
    // text, so the painter measures no overlay.
    let (document, cascade, _, div) = generated_scene(
        r#"div::before { content: "A"; position: absolute } div::after { content: "B "; position: fixed }"#,
        |doc, div| {
            doc.append_text(div, "x");
        },
    );
    assert_eq!(
        generated_pseudo_text_height(
            &document,
            &cascade,
            div,
            raikiri_style::PseudoElem::Before,
            &snapshots,
        ),
        0.0
    );
    assert_eq!(
        generated_pseudo_text_advance(
            &document,
            &cascade,
            div,
            raikiri_style::PseudoElem::After,
            &snapshots,
        ),
        0.0
    );
}

fn list_fixture_with_engine() -> (Document, CascadeResult, usize) {
    let (mut document, cascade, first, _) = list_fixture(
        "display:list-item;list-style-type:decimal;list-style-position:outside;\
         font-family:Ahem;font-size:10px",
        "display:list-item",
        None,
    );
    let dir = std::path::Path::new(FONT_DIR);
    let collection = raikiri_dom::build_wpt_font_collection(dir).expect("collection");
    document.set_font_collection_with_limits(collection, shodo::limits::Limits::default());
    (document, cascade, first)
}

#[test]
fn inside_marker_legacy_painter_remains_available_without_an_ifc_owner() {
    let (document, mut cascade, first) = list_fixture_with_engine();
    cascade.computed[first].list_style_position = raikiri_style::ListStylePosition::Inside;
    assert!(!document.get_node(first).unwrap().is_ifc_root());
    let mut scene = Scene::new();
    paint_list_marker(
        &mut scene, &document, &cascade, first, 0.0, 0.0, 200.0, 30.0, 0.0,
    );
    assert_eq!(glyph_xs(&scene), [0.0, 10.0, 20.0]);
}

#[test]
fn explicit_marker_content_suppresses_legacy_image_paint() {
    struct Pixels;
    impl ImagePixelSource for Pixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                8,
                8,
                [255, 0, 0, 255].repeat(64),
            )))
        }
    }
    for content in ["none", "'text'"] {
        let sheet = format!("li::marker{{content:{content}}}");
        let (mut doc, cascade, item, _) = list_fixture(
            "display:list-item;list-style:inside url(https://images.test/marker.png)",
            "display:none",
            Some(&sheet),
        );
        doc.set_font_collection(
            raikiri_dom::build_wpt_font_collection(std::path::Path::new(FONT_DIR)).unwrap(),
        );
        let mut scene = Scene::new();
        paint_list_marker_with_snapshots(
            &crate::walk::ImageBrushCache::default(),
            &mut scene,
            &doc,
            &cascade,
            item,
            0.0,
            0.0,
            100.0,
            30.0,
            0.0,
            (0.0, f32::INFINITY, false),
            &raikiri_dom::CompactCounterSnapshots::default(),
            Some(&Pixels),
        );
        assert!(!scene.commands.iter().any(|command| matches!(command,
            RenderCommand::Fill(fill) if matches!(fill.brush, anyrender::Paint::Image(_)))));
        assert_eq!(glyph_xs(&scene).is_empty(), content == "none");
    }
}

#[test]
fn a_list_marker_is_measured_and_drawn_with_the_document_font() {
    // The marker text is "1. " (three glyphs, the last one a space). Its ink
    // width is 20, but the outside marker includes the full 30px advance.
    // Chromium's Ahem reference places it 30px before the principal box.
    let (document, cascade, first) = list_fixture_with_engine();
    let mut scene = Scene::new();
    paint_list_marker(
        &mut scene, &document, &cascade, first, 0.0, 0.0, 200.0, 30.0, 0.0,
    );
    assert_eq!(glyph_xs(&scene), [-30.0, -20.0, -10.0]);
    // The marker is measured and drawn from one engine result.
    assert_eq!(document.standalone_text_calls(), 1);
}

#[test]
fn whitespace_only_marker_content_has_no_glyph_paint() {
    let (document, cascade, first, _) = list_fixture(
        "display:list-item",
        "display:none",
        Some("li::marker{content:' '}"),
    );
    let mut scene = Scene::new();
    paint_list_marker(
        &mut scene, &document, &cascade, first, 0.0, 0.0, 200.0, 30.0, 0.0,
    );
    assert!(scene.commands.is_empty());
}

fn fragmented_flex_float_paint_fixture() -> (Document, CascadeResult, Scene, usize) {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let multicol = document.append_element(
        Some(body),
        "div",
        Some("display:block;width:300px;columns:100px auto;max-height:160px;border:3px solid pink"),
    );
    let flex = document.append_element(Some(multicol), "div", Some("display:flex"));
    let flex_item = document.append_element(
        Some(flex),
        "div",
        Some("border:4px solid teal;outline:4px solid blue"),
    );
    document.append_element(
        Some(flex_item),
        "div",
        Some("float:left;border:3px solid black;height:500px;width:100px;background:yellow"),
    );
    document.append_element(Some(flex_item), "br", None::<&str>);
    let second_float = document.append_element(
        Some(flex_item),
        "div",
        Some("float:left;background:cyan;width:100px"),
    );
    document.append_element(
        Some(second_float),
        "div",
        Some("display:inline-block;width:30px;height:30px;background:purple"),
    );
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let mut page = raikiri_traits::PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    raikiri_dom::layout_single_page(&mut document, &cascade, page).expect("layout Ok");
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &document, &cascade, page).expect("paint succeeds");
    (document, cascade, scene, second_float)
}

#[test]
fn paint_document_uses_each_nested_float_fragment_once() {
    let (_, _, scene, _) = fragmented_flex_float_paint_fixture();
    let cyan = anyrender::Paint::Solid(peniko::Color::from_rgba8(0, 255, 255, 255));
    let cyan_fills: Vec<_> = scene
        .commands
        .iter()
        .enumerate()
        .filter_map(|(index, command)| match command {
            RenderCommand::Fill(fill) if fill.brush == cyan => Some((index, fill)),
            _ => None,
        })
        .collect();
    assert_eq!(cyan_fills.len(), 1, "the float background paints once");
    let (fill_index, fill) = cyan_fills[0];
    let fill_bounds = kurbo::Shape::bounding_box(&fill.shape);
    let fill_origin = fill.transform * fill_bounds.origin();
    assert!(
        fill_origin.x > 150.0,
        "the cyan float should be painted in column two, at x={}, not its unfragmented location",
        fill_origin.x
    );
    assert!(
        fill_origin.y < 200.0,
        "the stale y=510 placement must not be painted: y={}",
        fill_origin.y
    );

    let column_clip = scene.commands[..fill_index]
        .iter()
        .rev()
        .find_map(|command| match command {
            RenderCommand::PushClipLayer(clip) => {
                let bounds = kurbo::Shape::bounding_box(&clip.clip);
                ((bounds.width() - 142.0).abs() < 0.01 && (bounds.height() - 160.0).abs() < 0.01)
                    .then_some((clip, bounds))
            }
            _ => None,
        })
        .expect("the second column clips the float fragment");
    let clip_origin = column_clip.0.transform * column_clip.1.origin();
    assert!(clip_origin.x <= fill_origin.x);
    assert!(clip_origin.x + 142.0 >= fill_origin.x + fill_bounds.width());
}

#[test]
fn generated_flow_height_skips_a_node_already_queued_from_a_duplicate_child() {
    let mut document = Document::new();
    let parent = document.append_element(Some(0), "div", Some("display:block"));
    let child = document.append_element(Some(parent), "div", Some("display:block"));
    document.attach_child(parent, child);

    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let mut cache = std::collections::HashMap::new();

    assert_eq!(
        generated_flow_height(
            &document,
            &cascade,
            parent,
            &raikiri_dom::CompactCounterSnapshots::default(),
            &mut cache
        ),
        0.0
    );
}

#[test]
fn generated_flow_height_caches_zero_for_an_unknown_node_id() {
    let document = Document::new();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let mut cache = std::collections::HashMap::new();

    assert_eq!(
        generated_flow_height(
            &document,
            &cascade,
            usize::MAX,
            &raikiri_dom::CompactCounterSnapshots::default(),
            &mut cache
        ),
        0.0
    );
    assert_eq!(cache.get(&usize::MAX), Some(&0.0));
}

#[test]
fn large_inset_corner_background_is_cropped_not_rescaled() {
    for radius in ["100px 0 0 0", "100px 0 0 0 / 80px 0 0 0"] {
        let scene = transform_markup_scene(&format!(
            "<body style='margin:0'><div style='position:absolute;left:0;top:0;box-sizing:border-box;width:100px;height:100px;padding:20px;background:red;background-clip:content-box;border-radius:{radius}'></div></body>"
        ));
        let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |out| out.append_scene(scene, Affine::IDENTITY),
            100,
            100,
        );
        let offset = (21 * 100 + 85) * 4;
        assert_eq!(
            &rgba[offset..offset + 4],
            &[255, 255, 255, 255],
            "{radius}: outside content edge"
        );
        let inside = (70 * 100 + 70) * 4;
        assert_eq!(
            &rgba[inside..inside + 4],
            &[255, 0, 0, 255],
            "{radius}: missing inside curve"
        );
        if radius == "100px 0 0 0" {
            let outside_curve = (30 * 100 + 50) * 4;
            assert_eq!(
                &rgba[outside_curve..outside_curve + 4],
                &[255, 255, 255, 255],
                "curve was rescaled instead of cropped"
            );
        }
    }
}

#[test]
fn large_inset_corner_border_has_no_hole_outside_padding_edge() {
    let scene = transform_markup_scene(
        "<body style='margin:0'><div style='position:absolute;left:0;top:0;box-sizing:border-box;width:100px;height:100px;border:20px solid red;border-radius:100px 0 0 0'></div></body>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        100,
    );
    let border = (21 * 100 + 85) * 4;
    assert_eq!(&rgba[border..border + 4], &[255, 0, 0, 255]);
    let padding = (70 * 100 + 70) * 4;
    assert_eq!(&rgba[padding..padding + 4], &[255, 255, 255, 255]);
}

#[test]
fn one_visible_overflow_axis_keeps_corner_content() {
    for axes in [
        "overflow-x:clip;overflow-y:visible",
        "overflow-x:visible;overflow-y:clip",
    ] {
        let scene = transform_markup_scene(&format!(
            "<body style='margin:0'><div style='position:absolute;left:0;top:0;width:100px;height:50px;{axes};border-radius:30px / 15px'><div style='width:100px;height:50px;background:green'></div></div></body>"
        ));
        let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |out| out.append_scene(scene, Affine::IDENTITY),
            100,
            50,
        );
        let corner = (2 * 100 + 8) * 4;
        assert_eq!(&rgba[corner..corner + 4], &[0, 128, 0, 255], "{axes}");
    }
}

#[test]
fn an_open_overflow_axis_keeps_ink_beyond_the_box() {
    for (axes, transform, inside, outside) in [
        (
            "overflow-x:clip;overflow-y:visible",
            "none",
            (30, 70),
            (70, 30),
        ),
        (
            "overflow-x:visible;overflow-y:clip",
            "none",
            (70, 30),
            (30, 70),
        ),
        (
            "overflow-x:clip;overflow-y:visible",
            "scale(2)",
            (30, 110),
            (110, 30),
        ),
        (
            "overflow-x:visible;overflow-y:clip",
            "scale(2)",
            (110, 30),
            (30, 110),
        ),
    ] {
        let scene = transform_markup_scene(&format!(
            "<body style='margin:0'><div style='position:absolute;left:20px;top:20px;width:20px;height:20px;{axes};border-radius:10px;transform:{transform};transform-origin:0 0'><div style='width:60px;height:60px;background:green'></div></div></body>"
        ));
        let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |out| out.append_scene(scene, Affine::IDENTITY),
            160,
            160,
        );
        for ((x, y), expected) in [(inside, [0, 128, 0, 255]), (outside, [255; 4])] {
            let offset = (y * 160 + x) * 4;
            assert_eq!(&rgba[offset..offset + 4], &expected, "{axes}; {transform}");
        }
    }
}

#[test]
fn body_overflow_propagated_to_the_viewport_keeps_ink_outside_the_body() {
    let scene = transform_markup_scene(
        "<body style='margin:0;width:20px;height:20px;overflow:hidden'><div style='width:80px;height:60px;background:green'></div></body>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        80,
    );
    let offset = (40 * 100 + 50) * 4;
    assert_eq!(&rgba[offset..offset + 4], &[0, 128, 0, 255]);
}

#[test]
fn an_open_axis_clip_stays_finite_when_nested_scales_underflow() {
    let mut markup = String::from("<body style='margin:0'>");
    for _ in 0..6 {
        markup.push_str("<div style='width:20px;height:20px;transform:scale(1e-30);transform-origin:0 0;overflow-x:clip;overflow-y:visible'>");
    }
    markup.push_str("<div style='width:60px;height:60px;background:green'></div>");
    for _ in 0..6 {
        markup.push_str("</div>");
    }
    markup.push_str("</body>");
    let scene = transform_markup_scene(&markup);
    let clips: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::PushClipLayer(clip) if clip.transform.determinant() == 0.0 => {
                Some(kurbo::Shape::bounding_box(&clip.clip))
            }
            _ => None,
        })
        .collect();
    assert!(!clips.is_empty(), "the combined transform must underflow");
    for bounds in clips {
        assert!(bounds.is_finite());
        assert_eq!(bounds.y0, 0.0);
        assert_eq!(bounds.y1, 0.0);
    }
}

#[test]
fn cropped_corner_paths_stay_inside_each_inner_edge() {
    use kurbo::Shape;
    for vertical_radius in [80.0, 100.0] {
        for corner in 0..4 {
            let mut horizontal = [ComputedLengthPercentage::Px(0.0); 4];
            let mut vertical = horizontal;
            horizontal[corner] = ComputedLengthPercentage::Px(100.0);
            vertical[corner] = ComputedLengthPercentage::Px(vertical_radius);
            let radius = ComputedBorderRadius::elliptical(horizontal, vertical);
            let path = rounded_background_path(
                20.0,
                20.0,
                80.0,
                80.0,
                &radius,
                (20.0, 20.0, 20.0, 20.0),
                (100.0, 100.0),
            )
            .unwrap();
            let bounds = path.bounding_box();
            assert!(
                bounds.x0 >= 20.0 - 1e-8
                    && bounds.y0 >= 20.0 - 1e-8
                    && bounds.x1 <= 80.0 + 1e-8
                    && bounds.y1 <= 80.0 + 1e-8,
                "corner {corner}: {bounds:?}"
            );
            assert_ne!(path.winding(Point::new(50.0, 50.0)), 0);
        }
    }
    let radius = ComputedBorderRadius::elliptical(
        [
            ComputedLengthPercentage::Px(100.0),
            ComputedLengthPercentage::Px(0.0),
            ComputedLengthPercentage::Px(0.0),
            ComputedLengthPercentage::Px(0.0),
        ],
        [
            ComputedLengthPercentage::Px(100.0),
            ComputedLengthPercentage::Px(0.0),
            ComputedLengthPercentage::Px(0.0),
            ComputedLengthPercentage::Px(0.0),
        ],
    );
    let empty = rounded_background_path(
        60.0,
        60.0,
        70.0,
        70.0,
        &radius,
        (60.0, 60.0, 30.0, 30.0),
        (100.0, 100.0),
    )
    .unwrap();
    assert!(empty.elements().is_empty());
    assert!(
        rounded_rect_path(0.0, 0.0, 0.0, 10.0, [[5.0, 5.0]; 4])
            .elements()
            .is_empty()
    );
}

#[test]
fn crossing_inner_corner_paths_keep_only_the_common_region() {
    use kurbo::Shape;
    for (pair, outside) in [
        ([0, 2], Point::new(78.0, 21.0)),
        ([1, 3], Point::new(21.0, 21.0)),
    ] {
        let mut values = [ComputedLengthPercentage::Px(0.0); 4];
        for corner in pair {
            values[corner] = ComputedLengthPercentage::Px(100.0);
        }
        let radius = ComputedBorderRadius::elliptical(values, values);
        let path = rounded_background_path(
            20.0,
            20.0,
            80.0,
            80.0,
            &radius,
            (20.0, 20.0, 20.0, 20.0),
            (100.0, 100.0),
        )
        .unwrap();
        assert_eq!(path.winding(outside), 0);
        assert_ne!(path.winding(Point::new(50.0, 50.0)), 0);
        let empty = rounded_background_path(
            40.0,
            40.0,
            60.0,
            60.0,
            &radius,
            (40.0, 40.0, 40.0, 40.0),
            (100.0, 100.0),
        )
        .unwrap();
        assert!(empty.elements().is_empty());
    }
}

const CROSSING_RADII: [&str; 2] = [
    "border-top-left-radius:100px;border-bottom-right-radius:100px",
    "border-top-right-radius:100px;border-bottom-left-radius:100px",
];

#[test]
fn large_crossing_inner_ellipses_stay_inside_the_outer_outline() {
    use kurbo::{PathEl, Shape};
    for (pair, outside) in [
        ([0, 2], Point::new(567.5, 6676.5)),
        ([1, 3], Point::new(9432.5, 6676.5)),
    ] {
        let mut radii = [[0.0, 0.0]; 4];
        for index in pair {
            radii[index] = [10000.0, 10000.0];
        }
        let outer = rounded_rect_path(0.0, 0.0, 10000.0, 10000.0, radii);
        assert_eq!(outer.winding(outside), 0);
        let inner = rounded_rect_path(
            1.0,
            1.0,
            9999.0,
            9999.0,
            inset_border_radii(radii, (1.0, 1.0, 1.0, 1.0)),
        );
        assert_eq!(inner.winding(outside), 0);
        assert_ne!(inner.winding(Point::new(5000.0, 5000.0)), 0);
        for element in inner.elements() {
            if let PathEl::MoveTo(point) | PathEl::LineTo(point) = element {
                assert_ne!(outer.winding(*point), 0);
            }
        }
    }
}

#[test]
fn large_crossing_ellipse_border_does_not_paint_outside_its_box_shape() {
    for (radii, left) in [
        (
            "border-top-left-radius:10000px;border-bottom-right-radius:10000px",
            -520,
        ),
        (
            "border-top-right-radius:10000px;border-bottom-left-radius:10000px",
            -9385,
        ),
    ] {
        let scene = transform_markup_scene(&format!(
            "<body style='margin:0'><div style='position:absolute;left:{left}px;top:-6640px;box-sizing:border-box;width:10000px;height:10000px;border:1px solid red;{radii}'></div></body>"
        ));
        let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |out| out.append_scene(scene, Affine::IDENTITY),
            100,
            100,
        );
        let offset = (36 * 100 + 47) * 4;
        assert_eq!(&rgba[offset..offset + 4], &[255, 255, 255, 255]);
        assert!(
            rgba.chunks_exact(4)
                .any(|pixel| u16::from(pixel[0]) > u16::from(pixel[1]) + 30)
        );
    }
}

fn crossing_corner_pixels(style: &str, content: &str) -> Vec<u8> {
    let scene = transform_markup_scene(&format!(
        "<body style='margin:0'><div style='position:absolute;left:0;top:0;box-sizing:border-box;width:100px;height:100px;{style}'>{content}</div></body>"
    ));
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        100,
    )
}

#[test]
fn crossing_inner_corner_backgrounds_do_not_paint_reversed_islands() {
    for (radii, outside) in CROSSING_RADII.into_iter().zip([(78, 21), (21, 21)]) {
        let partial = crossing_corner_pixels(
            &format!(
                "{radii};border:20px solid transparent;background:red;background-clip:padding-box"
            ),
            "",
        );
        let offset = (outside.1 * 100 + outside.0) * 4;
        assert_eq!(&partial[offset..offset + 4], &[255, 255, 255, 255]);
        let center = (50 * 100 + 50) * 4;
        assert_eq!(&partial[center..center + 4], &[255, 0, 0, 255]);
        let empty = crossing_corner_pixels(
            &format!(
                "{radii};border:40px solid transparent;background:red;background-clip:padding-box"
            ),
            "",
        );
        assert_eq!(&empty[center..center + 4], &[255, 255, 255, 255]);
    }
}

#[test]
fn crossing_inner_corner_empty_ring_retains_the_outer_border() {
    for radii in CROSSING_RADII {
        let rgba = crossing_corner_pixels(
            &format!("{radii};border:40px solid red;background:blue;background-clip:padding-box"),
            "",
        );
        let center = (50 * 100 + 50) * 4;
        assert_eq!(&rgba[center..center + 4], &[255, 0, 0, 255]);
    }
}

#[test]
fn crossing_inner_corner_empty_overflow_clip_hides_descendants() {
    for radii in CROSSING_RADII {
        let rgba = crossing_corner_pixels(
            &format!("{radii};border:40px solid transparent;overflow:hidden"),
            "<div style='width:100px;height:100px;background:red'></div>",
        );
        let center = (50 * 100 + 50) * 4;
        assert_eq!(&rgba[center..center + 4], &[255, 255, 255, 255]);
    }
}

#[test]
fn corner_arc_flattening_preserves_endpoints_with_bounded_finite_output() {
    let collapsed = Point::new(10.0, 20.0);
    let mut points = vec![collapsed];
    flatten_corner_arc(
        Arc::new(collapsed, Vec2::ZERO, 0.0, FRAC_PI_2, 0.0),
        FRAC_PI_2,
        0,
        &mut points,
    );
    assert!(points.iter().all(|point| *point == collapsed));
    let extent = 1e18;
    let arc = Arc::new(
        Point::ORIGIN,
        Vec2::new(extent, extent),
        0.0,
        FRAC_PI_2,
        0.0,
    );
    let mut points = vec![Point::new(extent, 0.0)];
    flatten_corner_arc(arc, FRAC_PI_2, 0, &mut points);
    assert!(points.len() <= 1025);
    assert_eq!(points.first(), Some(&Point::new(extent, 0.0)));
    let (sin, cos) = FRAC_PI_2.sin_cos();
    assert_eq!(points.last(), Some(&Point::new(extent * cos, extent * sin)));
    assert!(points.iter().all(|point| point.x.is_finite()
        && point.y.is_finite()
        && (0.0..=extent).contains(&point.x)
        && (0.0..=extent).contains(&point.y)));
}

#[test]
fn review_positioned_subtree_is_not_replayed_with_each_plain_wrapper_fragment() {
    let scene = transform_markup_scene(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='position:relative'><div style='height:75px;break-before:avoid'></div><div style='height:75px'></div><div style='position:absolute;left:0;top:0;width:10px;height:10px;background:red'></div></div></div></body>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 800 + x) * 4..(y * 800 + x) * 4 + 4];
    assert_eq!(pixel(5, 5), &[255, 0, 0, 255]);
    assert_eq!(pixel(55, 5), &[255, 255, 255, 255]);
}

#[test]
fn review_float_overflow_does_not_extend_the_plain_wrapper_background() {
    let scene = transform_markup_scene(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='background:red'><div style='float:left;width:10px;height:80px'></div><div style='height:20px;break-before:avoid'></div></div></div></body>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 800 + x) * 4..(y * 800 + x) * 4 + 4];
    assert_eq!(pixel(40, 10), &[255, 0, 0, 255]);
    assert_eq!(pixel(40, 50), &[255, 255, 255, 255]);
}

#[test]
fn review_replaced_canvas_paints_its_monolithic_content_once() {
    let mut parsed = raikiri_html::parse(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='height:30px;break-before:avoid'></div><canvas id='canvas' width='20' height='150' style='display:block;width:20px;height:150px'></canvas></div></body>".as_bytes(),
        &raikiri_html::ParseOptions::new(),
    ).unwrap();
    let canvas = (0..parsed.dom.node_count())
        .find(|&id| parsed.dom.is_canvas_element(id))
        .unwrap();
    parsed
        .dom
        .canvas_fill_rect(canvas, 0, 0, 20, 75, [255, 0, 0, 255]);
    parsed
        .dom
        .canvas_fill_rect(canvas, 0, 75, 20, 75, [0, 128, 0, 255]);
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4).unwrap();
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 800 + x) * 4..(y * 800 + x) * 4 + 4];
    assert_eq!(pixel(10, 50), &[255, 255, 255, 255]);
    assert_eq!(pixel(55, 10), &[255, 0, 0, 255]);
    assert_eq!(pixel(55, 100), &[0, 128, 0, 255]);
    assert_eq!(pixel(105, 10), &[255, 255, 255, 255]);
}

#[test]
fn review_rtl_column_colors_follow_the_containers_inline_direction() {
    let scene = transform_markup_scene(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='direction:rtl;columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='height:60px;background:red'></div><div style='height:60px;break-before:avoid;background:green'></div></div></body>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 800 + x) * 4..(y * 800 + x) * 4 + 4];
    assert_eq!(pixel(60, 10), &[255, 0, 0, 255]);
    assert_eq!(pixel(10, 10), &[0, 128, 0, 255]);
}

#[test]
fn review_zero_height_forced_boundary_paints_only_in_the_next_column() {
    let scene = transform_markup_scene(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='height:0;break-after:column'></div><div style='height:20px;background:green'></div></div></body>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 800 + x) * 4..(y * 800 + x) * 4 + 4];
    assert_eq!(pixel(10, 10), &[255, 255, 255, 255]);
    assert_eq!(pixel(60, 10), &[0, 128, 0, 255]);
}

#[test]
fn review_fragmented_list_item_paints_its_marker_on_the_first_fragment_only() {
    let scene = transform_markup_scene(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='margin-left:40px;columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='display:list-item;list-style:disc outside'><div style='height:60px'></div><div style='height:60px;break-before:avoid'></div></div></div></body>",
    );
    let marker_runs = scene
        .commands
        .iter()
        .filter(|c| matches!(c, RenderCommand::GlyphRun(_)))
        .count();
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let ink = |start: usize, end: usize| {
        (0..30)
            .flat_map(|y| (start..end).map(move |x| (y * 800 + x) * 4))
            .filter(|&i| rgba[i..i + 4] != [255, 255, 255, 255])
            .count()
    };
    assert!(ink(15, 40) > 0);
    assert_eq!(ink(65, 90), 0);
    assert_eq!(marker_runs, 1);
}

#[test]
fn review_text_bearing_box_background_follows_its_forced_column_edge() {
    let scene = transform_markup_scene(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='height:20px'></div><div style='height:40px;break-before:column;background:green;color:white'>X</div></div></body>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 800 + x) * 4..(y * 800 + x) * 4 + 4];
    assert_eq!(pixel(40, 30), &[255, 255, 255, 255]);
    assert_eq!(pixel(90, 30), &[0, 128, 0, 255]);
}

#[test]
fn review_normal_forced_after_moves_float_ink_to_the_new_column() {
    let scene = transform_markup_scene(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='height:30px;break-after:column'></div><div style='float:left;width:10px;height:20px;background:green'></div><div style='height:20px'></div></div></body>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 800 + x) * 4..(y * 800 + x) * 4 + 4];
    assert_eq!(pixel(5, 35), &[255, 255, 255, 255]);
    assert_eq!(pixel(55, 5), &[0, 128, 0, 255]);
}

fn review_formatting_context_background_follows_its_forced_edge(display: &str) {
    let scene = transform_markup_scene(&format!(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='height:20px'></div><div style='display:{display};height:40px;break-before:column;background:green'><div style='width:10px;height:10px'></div></div></div></body>",
    ));
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 800 + x) * 4..(y * 800 + x) * 4 + 4];
    assert_eq!(pixel(40, 30), &[255, 255, 255, 255]);
    assert_eq!(pixel(90, 30), &[0, 128, 0, 255]);
}

#[test]
fn review_flex_root_background_follows_its_forced_column_edge() {
    review_formatting_context_background_follows_its_forced_edge("flex");
}

#[test]
fn review_grid_root_background_follows_its_forced_column_edge() {
    review_formatting_context_background_follows_its_forced_edge("grid");
}

#[test]
fn review_column_content_keeps_the_container_border_and_padding_clear() {
    let scene = transform_markup_scene(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;box-sizing:border-box;width:130px;height:130px;padding:10px;border:5px solid blue'><div style='height:20px;background:green;break-before:avoid'></div></div></body>",
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 800 + x) * 4..(y * 800 + x) * 4 + 4];
    assert_eq!(pixel(2, 2), &[0, 0, 255, 255]);
    assert_eq!(pixel(10, 10), &[255, 255, 255, 255]);
    assert_eq!(pixel(20, 20), &[0, 128, 0, 255]);
}

fn review_generated_content_is_not_repeated_across_columns(atomic: bool) {
    let wrapper_style = if atomic { "height:150px" } else { "" };
    let children = if atomic {
        ""
    } else {
        "<div style='height:60px'></div><div style='height:60px;break-before:avoid'></div>"
    };
    let scene = transform_markup_scene(&format!(
        "<!DOCTYPE html><style>#wrapper::before{{content:'X';color:red}}#wrapper::after{{content:'Y';color:blue}}</style><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div id='wrapper' style='{wrapper_style}'>{children}</div><div style='height:1px;break-before:avoid'></div></div></body>",
    ));
    let glyph_runs = scene
        .commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::GlyphRun(_)))
        .count();
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let red_ink = |start: usize, end: usize| {
        (0..30)
            .flat_map(|y| (start..end).map(move |x| (y * 800 + x) * 4))
            .filter(|&i| rgba[i] > rgba[i + 1] && rgba[i] > rgba[i + 2])
            .count()
    };
    assert!(red_ink(0, 50) > 0);
    assert_eq!(red_ink(50, 100), 0);
    assert_eq!(glyph_runs, 2);
}

#[test]
fn review_resumed_wrapper_generated_content_paints_once() {
    review_generated_content_is_not_repeated_across_columns(false);
}

#[test]
fn review_generated_only_atomic_box_keeps_one_pseudo_subtree() {
    review_generated_content_is_not_repeated_across_columns(true);
}

#[test]
fn review_list_marker_preserves_unrelated_ancestor_fragment_state() {
    let scene = transform_markup_scene(
        "<!DOCTYPE html><body style='margin:0;background:white'><div style='margin-left:40px;columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='height:20px'></div><div style='height:60px;break-before:column'><div style='display:list-item;list-style:disc outside;height:20px'></div></div></div></body>",
    );
    let marker_runs = scene
        .commands
        .iter()
        .filter(|c| matches!(c, RenderCommand::GlyphRun(_)))
        .count();
    assert_eq!(marker_runs, 1);
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        800,
        600,
    );
    let ink = |start: usize, end: usize| {
        (0..30)
            .flat_map(|y| (start..end).map(move |x| (y * 800 + x) * 4))
            .filter(|&i| rgba[i..i + 4] != [255, 255, 255, 255])
            .count()
    };
    assert_eq!(ink(15, 40), 0);
    assert!(ink(65, 90) > 0);
}

#[test]
fn review_float_text_ink_keeps_joint_exclusion_when_a_break_constraint_is_added() {
    let mut baseline_ink = None;
    for edge in ["", "break-before:avoid"] {
        let markup = format!(
            "<!DOCTYPE html><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='float:left;width:20px;height:40px;background:green'></div><div style='height:40px;font-family:Ahem;font-size:20px;line-height:20px;color:red'>M M</div><div style='height:1px;{edge}'></div></div></body>"
        );
        let mut parsed =
            raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
        let fonts = raikiri_dom::build_wpt_font_collection(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../raikiri-dom/tests/data/text-autospace"
        )))
        .unwrap();
        parsed
            .dom
            .set_font_collection_with_limits(fonts, shodo::limits::Limits::default());
        let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
        raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
        let mut scene = Scene::new();
        crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4).unwrap();
        let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |renderer| renderer.append_scene(scene, Affine::IDENTITY),
            800,
            600,
        );
        let red_over_float = (2..18)
            .flat_map(|y| (2..18).map(move |x| (y * 800 + x) * 4))
            .filter(|&i| rgba[i] > rgba[i + 1] && rgba[i] > rgba[i + 2])
            .count();
        let all_red = (0..40)
            .flat_map(|y| (0..100).map(move |x| (y * 800 + x) * 4))
            .filter(|&i| rgba[i] > rgba[i + 1] && rgba[i] > rgba[i + 2])
            .count();
        assert!(all_red > 0);
        if let Some(expected) = baseline_ink {
            assert_eq!(all_red, expected);
        } else {
            baseline_ink = Some(all_red);
        }
        assert_eq!(red_over_float, 0, "{edge}");
    }
}

#[test]
fn review_full_width_float_keeps_displaced_text_ink_when_avoidance_is_added() {
    let mut baseline_ink = None;
    for edge in ["", "break-before:avoid"] {
        let markup = format!(
            "<!DOCTYPE html><body style='margin:0;background:white'><div style='columns:2;column-fill:auto;gap:0;width:100px;height:100px'><div style='float:left;width:100px;height:40px;background:green'></div><div style='height:60px;font-family:Ahem;font-size:20px;line-height:20px;color:red'>M M</div><div style='height:1px;{edge}'></div></div></body>"
        );
        let mut parsed =
            raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
        let fonts = raikiri_dom::build_wpt_font_collection(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../raikiri-dom/tests/data/text-autospace"
        )))
        .unwrap();
        parsed
            .dom
            .set_font_collection_with_limits(fonts, shodo::limits::Limits::default());
        let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
        raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
        let mut scene = Scene::new();
        crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4).unwrap();
        let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |renderer| renderer.append_scene(scene, Affine::IDENTITY),
            800,
            600,
        );
        let red_over_float = (2..18)
            .flat_map(|y| (2..18).map(move |x| (y * 800 + x) * 4))
            .filter(|&i| rgba[i] > rgba[i + 1] && rgba[i] > rgba[i + 2])
            .count();
        let all_red = (0..100)
            .flat_map(|y| (0..100).map(move |x| (y * 800 + x) * 4))
            .filter(|&i| rgba[i] > rgba[i + 1] && rgba[i] > rgba[i + 2])
            .count();
        assert!(all_red > 0);
        if let Some(expected) = baseline_ink {
            assert_eq!(all_red, expected);
        } else {
            baseline_ink = Some(all_red);
        }
        assert_eq!(red_over_float, 0, "{edge}");
    }
}

fn review_body_page_buffers(body_style: &str, content: &str) -> Vec<Vec<u8>> {
    let markup = format!(
        "<!DOCTYPE html><body style='margin:0;background:white;{body_style}'>{content}</body>"
    );
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = raikiri_dom::layout_pages(&mut parsed.dom, &cascade, page).unwrap();
    assert_eq!(pages.len(), 2);
    (0..2)
        .map(|index| {
            let mut scene = Scene::new();
            crate::paint_single_page_with_origin_and_page(
                &mut scene,
                &parsed.dom,
                &cascade,
                page,
                index as f32 * 100.0,
                index,
                2,
                index == 1,
            )
            .unwrap();
            anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
                |renderer| renderer.append_scene(scene, Affine::IDENTITY),
                100,
                100,
            )
        })
        .collect()
}

fn review_fitting_page_pair_colors(body_style: &str, content: &str) {
    let rgba = review_body_page_buffers(body_style, content);
    let pixel =
        |page: usize, x: usize, y: usize| &rgba[page][(y * 100 + x) * 4..(y * 100 + x) * 4 + 4];
    assert_eq!(pixel(0, 10, 70), &[255, 255, 255, 255]);
    assert_eq!(pixel(1, 10, 10), &[0, 128, 0, 255]);
    assert_eq!(pixel(1, 10, 40), &[255, 0, 0, 255]);
}

#[test]
fn review_ignored_flex_float_page_pair_keeps_both_colors_together() {
    review_fitting_page_pair_colors(
        "display:flex;flex-direction:column",
        "<div style='flex-shrink:0;height:60px'></div><div style='flex-shrink:0;float:left;height:30px;background:green;break-after:avoid-page'></div><div style='flex-shrink:0;height:30px;background:red;break-inside:avoid'></div>",
    );
}

#[test]
fn review_contents_page_pair_keeps_both_colors_together() {
    review_fitting_page_pair_colors(
        "",
        "<div style='height:60px'></div><div style='display:contents'><div style='height:30px;background:green;break-inside:avoid'></div><div style='height:30px;background:red;break-before:avoid;break-inside:avoid'></div></div>",
    );
}

#[test]
fn review_plain_child_page_edge_keeps_both_parent_colors_together() {
    for (after, before) in [
        ("break-after:avoid-page", ""),
        ("", "break-before:avoid-page"),
    ] {
        review_fitting_page_pair_colors(
            "",
            &format!(
                "<div style='height:60px'></div><div style='background:green;break-inside:avoid'><div style='height:30px;{after}'></div></div><div style='background:red;break-inside:avoid'><div style='height:30px;{before}'></div></div>"
            ),
        );
    }
}

/// A pixel source whose natural size and decoded pixels are set per test.
struct BorderImagePixels {
    natural: Option<raikiri_traits::ImageIntrinsicSize>,
    decoded: Option<raikiri_traits::DecodedImage>,
}

impl BorderImagePixels {
    /// A 3×3 opaque image with natural size 3×3.
    fn opaque() -> Self {
        Self {
            natural: Some(raikiri_traits::ImageIntrinsicSize::new(
                Some(3.0),
                Some(3.0),
                Some(1.0),
            )),
            decoded: Some(raikiri_traits::DecodedImage::new(
                3,
                3,
                [0, 255, 0, 255].repeat(9),
            )),
        }
    }
}

impl ImagePixelSource for BorderImagePixels {
    fn get_decoded(&self, _: &url::Url) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
        self.decoded.clone().map(std::sync::Arc::new)
    }
    fn intrinsic_size(&self, _: &url::Url) -> Option<raikiri_traits::ImageIntrinsicSize> {
        self.natural
    }
}

/// The fills that painting the root element's border with `style` records,
/// and the number of warnings it reports.
fn root_border_fills(style: &str, pixel_source: Option<&dyn ImagePixelSource>) -> (usize, usize) {
    let mut document = root_border_document(style);
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_laid_out_document_decorations(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &mut document,
        &cascade,
        PageBox::A4,
        pixel_source,
        &mut warnings,
    );
    let fills = scene
        .commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::Fill(_)))
        .count();
    (fills, warnings.len())
}

const URL_BORDER_IMAGE: &str =
    "border: 5px solid red; border-image: url(https://images.test/border.png) 1 fill";

#[test]
fn a_url_border_image_draws_each_part_instead_of_the_border() {
    let pixels = BorderImagePixels::opaque();
    // Nine parts of one stretched tile each.
    assert_eq!(root_border_fills(URL_BORDER_IMAGE, Some(&pixels)), (9, 0));
}

/// Pixels for `url` only, so a test sees which URL paint asked for.
struct PixelsAt {
    url: url::Url,
    pixels: BorderImagePixels,
}

impl ImagePixelSource for PixelsAt {
    fn get_decoded(&self, url: &url::Url) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
        (*url == self.url)
            .then(|| self.pixels.get_decoded(url))
            .flatten()
    }
    fn intrinsic_size(&self, url: &url::Url) -> Option<raikiri_traits::ImageIntrinsicSize> {
        (*url == self.url)
            .then(|| self.pixels.intrinsic_size(url))
            .flatten()
    }
}

#[test]
fn a_relative_border_image_url_resolves_against_the_document_base_url() {
    let source = PixelsAt {
        url: url::Url::parse("https://images.test/dir/border.png").unwrap(),
        pixels: BorderImagePixels::opaque(),
    };
    let fills = |base_url: Option<&str>| {
        let mut document =
            root_border_document("border:5px solid red;border-image:url(border.png#part) 1 fill");
        document.set_base_url(base_url.map(|base| url::Url::parse(base).unwrap()));
        let rules = build_rule_tree(&document);
        let cascade = cascade(&document, &rules).expect("cascade Ok");
        let mut scene = Scene::new();
        let mut warnings = Vec::new();
        paint_laid_out_document_decorations(
            &crate::walk::ImageBrushCache::for_document(&document),
            &mut scene,
            &mut document,
            &cascade,
            PageBox::A4,
            Some(&source),
            &mut warnings,
        );
        scene
            .commands
            .iter()
            .filter(|command| matches!(command, RenderCommand::Fill(_)))
            .count()
    };
    // The nine parts of the image replace the border.
    assert_eq!(fills(Some("https://images.test/dir/page.html")), 9);
    // Without a base the URL names nothing, so the border is painted.
    assert_eq!(fills(None), 4);
}

#[test]
fn empty_and_fragment_only_image_urls_name_no_image_even_with_a_base_url() {
    let mut document = Document::new();
    document.set_base_url(Some(
        url::Url::parse("https://images.test/page.html").unwrap(),
    ));
    let cache = crate::walk::ImageBrushCache::for_document(&document);
    for raw in ["", "  ", "#part", " #part"] {
        assert_eq!(cache.resolve_url(raw), None, "{raw:?}");
    }
    // An invalid absolute URL does not fall back to the base either.
    assert_eq!(cache.resolve_url("https://"), None);
    assert_eq!(
        cache
            .image_url("a.png#x")
            .map(|url| url.to_string())
            .as_deref(),
        Some("https://images.test/a.png")
    );
}

#[test]
fn a_url_border_image_that_cannot_be_displayed_leaves_the_border() {
    let no_natural_size = BorderImagePixels {
        natural: None,
        ..BorderImagePixels::opaque()
    };
    assert_eq!(root_border_fills(URL_BORDER_IMAGE, None), (4, 0));
    assert_eq!(
        root_border_fills(URL_BORDER_IMAGE, Some(&no_natural_size)),
        (4, 0)
    );
}

#[test]
fn a_border_image_that_cannot_be_rasterized_warns_and_leaves_the_border() {
    let no_pixels = BorderImagePixels {
        decoded: None,
        ..BorderImagePixels::opaque()
    };
    let empty_pixels = BorderImagePixels {
        decoded: Some(raikiri_traits::DecodedImage::new(0, 0, Vec::new())),
        ..BorderImagePixels::opaque()
    };
    // Nonzero dimensions over a buffer too short to hold them.
    let short_pixels = BorderImagePixels {
        decoded: Some(raikiri_traits::DecodedImage::new(3, 3, vec![255; 8])),
        ..BorderImagePixels::opaque()
    };
    for source in [&no_pixels, &empty_pixels, &short_pixels] {
        assert_eq!(root_border_fills(URL_BORDER_IMAGE, Some(source)), (4, 1));
    }
}

#[test]
fn a_border_image_with_nothing_to_draw_still_hides_the_border() {
    let pixels = BorderImagePixels::opaque();
    // Zero image widths leave no part to draw.
    for style in [
        "border: 5px solid red; border-image: url(https://images.test/border.png) 1 / 0",
        "border: 5px solid red; border-image: linear-gradient(red, red) 1 / 0",
    ] {
        assert_eq!(root_border_fills(style, Some(&pixels)), (0, 0), "{style}");
    }
}

#[test]
fn a_gradient_border_image_fills_each_part_with_its_first_color() {
    assert_eq!(
        root_border_fills(
            "border: 5px solid red; border-image: linear-gradient(lime, blue) 1 fill",
            None,
        ),
        (9, 0)
    );
}

/// The image brushes of the fills that painting the root element's border
/// with `style` records over a 3×3 image.
fn root_border_brush_sizes(style: &str) -> Vec<(u32, u32)> {
    border_brush_sizes(
        style,
        &crate::walk::ImageBrushCache::default(),
        &BorderImagePixels::opaque(),
    )
}

/// The image brushes of the fills that painting the root element's border
/// with `style` records, through `cache` over `pixels`.
fn border_brush_sizes(
    style: &str,
    cache: &crate::walk::ImageBrushCache,
    pixels: &BorderImagePixels,
) -> Vec<(u32, u32)> {
    let mut document = root_border_document(style);
    let cascade = cascade(&document, &build_rule_tree(&document)).expect("cascade Ok");
    let mut scene = Scene::new();
    paint_laid_out_document_decorations(
        cache,
        &mut scene,
        &mut document,
        &cascade,
        PageBox::A4,
        Some(pixels),
        &mut Vec::new(),
    );
    scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) => match &fill.brush {
                anyrender::Paint::Image(image) => Some((image.image.width, image.image.height)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn separate_slices_crop_their_own_pixels() {
    let sizes = root_border_brush_sizes(
        "border: 5px solid red; border-image: url(https://images.test/border.png) 1 fill",
    );
    assert_eq!(sizes, [(1, 1); 9]);
}

#[test]
fn overlapping_slices_share_the_whole_image() {
    // Slices of 2 of 3 pixels make the corners overlap.
    let sizes = root_border_brush_sizes(
        "border: 5px solid red; border-image: url(https://images.test/border.png) 2",
    );
    assert_eq!(sizes, [(3, 3); 4]);
}

/// An opaque 30×30 image with natural size 30×30.
fn large_border_image_pixels() -> BorderImagePixels {
    BorderImagePixels {
        natural: Some(raikiri_traits::ImageIntrinsicSize::new(
            Some(30.0),
            Some(30.0),
            Some(1.0),
        )),
        decoded: Some(raikiri_traits::DecodedImage::new(
            30,
            30,
            [0, 255, 0, 255].repeat(900),
        )),
    }
}

#[test]
fn border_image_parts_that_shrink_are_averaged_to_device_pixels() {
    let style = |border: u32| {
        format!(
            "border: {border}px solid red; border-image: url(https://images.test/border.png) 10"
        )
    };
    let raster = crate::walk::ImageBrushCache::default().with_device_scale(Some(1.0));
    // 10-unit slices drawn into 5px borders: the corners shrink on both axes
    // and the edges, which stretch along their length, on the thin one.
    assert_eq!(
        border_brush_sizes(&style(5), &raster, &large_border_image_pixels()),
        [
            (5, 5),
            (10, 5),
            (5, 5),
            (5, 10),
            (5, 10),
            (5, 5),
            (10, 5),
            (5, 5)
        ]
    );
    // A part that shrinks by less than one and a half keeps its pixels.
    assert_eq!(
        border_brush_sizes(&style(8), &raster, &large_border_image_pixels()),
        [(10, 10); 8]
    );
    // So does a vector output, which has no device pixels to average to.
    assert_eq!(
        border_brush_sizes(
            &style(5),
            &crate::walk::ImageBrushCache::default(),
            &large_border_image_pixels()
        ),
        [(10, 10); 8]
    );
    // The size follows the device pixels of a scaled output.
    let doubled = crate::walk::ImageBrushCache::default().with_device_scale(Some(2.0));
    assert_eq!(
        border_brush_sizes(&style(5), &doubled, &large_border_image_pixels()),
        [(10, 10); 8]
    );
}

#[test]
fn an_averaged_part_keeps_whole_pixels_along_an_axis_that_does_not_shrink() {
    // 21 rows, each a red of its own.
    let decoded = std::sync::Arc::new(raikiri_traits::DecodedImage::new(
        40,
        21,
        (0..21u8)
            .flat_map(|row| [row * 10, 0, 0, 255].repeat(40))
            .collect(),
    ));
    let part = raikiri_dom::image_geometry::BorderImagePart::new(
        (0.0, 0.0, 40.0, 10.5),
        (0.0, 0.0, 10.0, 10.5),
        10.0,
        10.5,
        vec![0.0],
        vec![0.0],
    );
    let crop = pixel_crop(&decoded, (0.0, 0.0), (40.0, 10.5)).unwrap();
    // A mirrored output counts its device pixels the same.
    let mirrored = DeviceGrid::new(-1.0, 10.0, 1.0, 0.0);
    let cache = crate::walk::ImageBrushCache::default();
    let averaged =
        |part: &_, grid| averaged_part_brush(&cache, &decoded, part, crop, (1.0, 1.0), grid);
    let (brush, to_image) = averaged(&part, Some(mirrored)).unwrap();
    // The width shrinks to the 10 device pixels; the height of 10.5 pixels
    // is no more than one and a half times the device pixels, so it keeps
    // the 11 whole rows the part rounds to.
    assert_eq!((brush.image.width, brush.image.height), (10, 11));
    for (row, pixels) in brush.image.data.data().chunks(10 * 4).enumerate() {
        assert!(
            pixels
                .chunks(4)
                .all(|pixel| pixel == [row as u8 * 10, 0, 0, 255]),
            "row {row}"
        );
    }
    assert_eq!(
        to_image.as_coeffs(),
        (Affine::scale_non_uniform(4.0, 10.5 / 11.0)).as_coeffs()
    );
    // Nothing to average on a vector output, or when no axis shrinks enough.
    assert!(averaged(&part, None).is_none());
    let mut wide = part;
    wide.tile_width = 30.0;
    assert!(averaged(&wide, Some(mirrored)).is_none());
}

#[test]
fn pixel_crops_keep_at_least_one_pixel() {
    let decoded = raikiri_traits::DecodedImage::new(4, 2, (0..32).collect());
    let crop = pixel_crop(&decoded, (1.2, 0.0), (1.4, 2.0)).unwrap();
    assert_eq!((crop.width(), crop.height()), (1, 2));
    let brush = crop.brush(&decoded).unwrap();
    assert_eq!(brush.image.data.data(), &[4, 5, 6, 7, 20, 21, 22, 23]);
    // A sliver that rounds to the far edge keeps the last pixel.
    let crop = pixel_crop(&decoded, (3.6, 1.6), (4.0, 2.0)).unwrap();
    assert_eq!((crop.x0, crop.y0, crop.x1, crop.y1), (3, 1, 4, 2));
    // A rectangle past the last pixel holds none.
    assert!(pixel_crop(&decoded, (4.0, 0.0), (5.0, 2.0)).is_none());
    // Pixels missing from the buffer give no brush.
    let short = raikiri_traits::DecodedImage::new(4, 2, vec![0; 8]);
    assert!(PixelCrop::whole(&short).brush(&short).is_none());
}

/// Records the raster size each decode asks for.
struct RasterSizeRecorder {
    pixels: BorderImagePixels,
    sizes: std::cell::RefCell<Vec<(f32, f32)>>,
}

impl ImagePixelSource for RasterSizeRecorder {
    fn get_decoded(&self, url: &url::Url) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
        self.pixels.get_decoded(url)
    }
    fn get_decoded_at_size(
        &self,
        url: &url::Url,
        size: raikiri_traits::ImageRasterSize,
        _: Option<u64>,
    ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
        self.sizes.borrow_mut().push((size.width, size.height));
        self.pixels.get_decoded(url)
    }
    fn intrinsic_size(&self, url: &url::Url) -> Option<raikiri_traits::ImageIntrinsicSize> {
        self.pixels.intrinsic_size(url)
    }
}

#[test]
fn a_border_image_is_rasterized_at_the_scale_its_parts_are_drawn() {
    let recorder = RasterSizeRecorder {
        pixels: BorderImagePixels::opaque(),
        sizes: Default::default(),
    };
    // One-unit slices of the 3×3 image drawn into 30px borders: ×30.
    root_border_fills(
        "border: 30px solid red; border-image: url(https://images.test/border.png) 1",
        Some(&recorder),
    );
    assert_eq!(recorder.sizes.borrow().as_slice(), [(90.0, 90.0)]);
}

#[test]
fn fixed_box_with_auto_insets_keeps_its_static_position_on_every_page() {
    let mut document = Document::new();
    let auto_id =
        document.append_element(Some(document.root_index()), "div", Some("position: fixed"));
    let left_id = document.append_element(
        Some(document.root_index()),
        "div",
        Some("position: fixed; left: 10px"),
    );
    let percent_id = document.append_element(
        Some(document.root_index()),
        "div",
        Some("position: fixed; top: calc(10% + 5px)"),
    );
    let bottom_id = document.append_element(
        Some(document.root_index()),
        "div",
        Some("position: fixed; bottom: calc(50% - 10px)"),
    );
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let layout = BoxLayout::new();
    let place = |id: usize, page_origin: f32| {
        fixed_position_px(
            &cascade.computed[id],
            &layout,
            (8.0, 48.0),
            0.0,
            false,
            800.0,
            page_origin,
            784.0,
            1000.0,
        )
    };
    // The static position is measured from the first page and repeated.
    assert_eq!(place(auto_id, 0.0), Some((8.0, 48.0)));
    assert_eq!(place(auto_id, 1000.0), Some((8.0, 1048.0)));
    // Only the axis whose insets are both auto keeps the static position.
    assert_eq!(place(left_id, 1000.0), Some((10.0, 1048.0)));
    // Percentages resolve against the page area instead.
    assert_eq!(place(percent_id, 1000.0), Some((8.0, 1105.0)));
    assert_eq!(place(bottom_id, 1000.0), Some((8.0, 1510.0)));
    // A static position far off the page is not pulled back onto it.
    let off_page = fixed_position_px(
        &cascade.computed[auto_id],
        &layout,
        (-5000.0, -9000.0),
        0.0,
        false,
        800.0,
        1000.0,
        784.0,
        1000.0,
    );
    assert_eq!(off_page, Some((-5000.0, -8000.0)));
    // A static position on the second page is measured from that page; that
    // page and every later one draw the box in the same place.
    let from_second_page = |page_origin: f32| {
        fixed_position_px(
            &cascade.computed[auto_id],
            &layout,
            (8.0, 1048.0),
            1000.0,
            false,
            800.0,
            page_origin,
            784.0,
            1000.0,
        )
    };
    assert_eq!(from_second_page(1000.0), Some((8.0, 1048.0)));
    assert_eq!(from_second_page(2000.0), Some((8.0, 2048.0)));
}

#[test]
fn a_standalone_after_paints_after_its_deferred_lines() {
    let (_, _, scene, _) = generated_scene(
        r#"div::after { content: "YY"; position: absolute }"#,
        |doc, div| {
            doc.append_text(div, "x");
        },
    );
    let runs: Vec<usize> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::GlyphRun(run) => Some(run.glyphs.len()),
            _ => None,
        })
        .collect();
    // The paragraph's one-glyph line comes first, then the positioned
    // two-glyph `::after`.
    assert_eq!(runs, [1, 2]);
}

#[test]
fn a_viewport_fixed_box_repeats_in_place_on_pages_along_the_x_axis() {
    let markup = "<!DOCTYPE html><html style='writing-mode:vertical-rl'><body style='margin:0;background:white'>\
        <div style='position:fixed;left:0;top:0;width:10px;height:10px;background:green'></div>\
        <div style='width:100px'></div><div style='width:100px'></div></body></html>";
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = raikiri_dom::layout_pages(&mut parsed.dom, &cascade, page).unwrap();
    assert_eq!(pages.len(), 2);
    for (index, slice) in (0u32..).zip(&pages) {
        let mut scene = Scene::new();
        crate::paint_single_page_with_origin_and_page(
            &mut scene,
            &parsed.dom,
            &cascade,
            page,
            slice.content_origin_y,
            index,
            2,
            index == 1,
        )
        .unwrap();
        let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |renderer| renderer.append_scene(scene, Affine::IDENTITY),
            100,
            100,
        );
        assert_eq!(
            &rgba[(5 * 100 + 5) * 4..][..4],
            &[0, 128, 0, 255],
            "page {index}"
        );
        assert_eq!(
            &rgba[(50 * 100 + 50) * 4..][..4],
            &[255, 255, 255, 255],
            "page {index}"
        );
    }
}

#[test]
fn a_narrower_page_along_the_x_axis_holds_its_band_against_its_right_edge() {
    let markup = "<!DOCTYPE html><html style='writing-mode:vertical-rl'><body style='margin:0;background:white'>\
        <div style='width:100px'></div><div style='width:30px;background:green'></div></body></html>";
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = raikiri_dom::layout_pages(&mut parsed.dom, &cascade, page).unwrap();
    assert_eq!(pages.len(), 2);
    // The second page is 60px wide; layout used the first page's 100px.
    let mut narrow = page;
    narrow.width = 60.0;
    let mut scene = Scene::new();
    crate::paint_single_page_with_origin_and_page_context_named_with_fixed_page_width(
        &mut scene,
        &parsed.dom,
        &cascade,
        narrow,
        pages[1].content_origin_y,
        1,
        2,
        true,
        None,
        None,
        100.0,
    )
    .unwrap();
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        60,
        100,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 60 + x) * 4..][..4];
    // The page's slice of the flow starts at its own right edge.
    assert_eq!(pixel(45, 50), &[0, 128, 0, 255]);
    assert_ne!(pixel(15, 50), &[0, 128, 0, 255]);
}

#[test]
fn a_page_along_the_x_axis_laid_out_at_its_own_width_is_not_shifted_again() {
    // A copy of the document laid out again at a later page's width is
    // painted with the first page's width still given for fixed boxes.
    let markup = "<!DOCTYPE html><html style='writing-mode:vertical-rl'><body style='margin:0;background:white'>\
        <div style='width:30px;background:green'></div></body></html>";
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    let mut page = PageBox::new();
    page.width = 60.0;
    page.height = 100.0;
    let pages = raikiri_dom::layout_pages(&mut parsed.dom, &cascade, page).unwrap();
    assert_eq!(pages.len(), 1);
    let mut scene = Scene::new();
    crate::paint_single_page_with_origin_and_page_context_named_with_fixed_page_width(
        &mut scene,
        &parsed.dom,
        &cascade,
        page,
        pages[0].content_origin_y,
        0,
        1,
        true,
        None,
        None,
        100.0,
    )
    .unwrap();
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        60,
        100,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 60 + x) * 4..][..4];
    assert_eq!(pixel(45, 50), &[0, 128, 0, 255]);
    assert_ne!(pixel(15, 50), &[0, 128, 0, 255]);
}

#[test]
fn a_zero_width_page_area_still_counts_as_laid_out() {
    let markup = "<!DOCTYPE html><html style='writing-mode:vertical-rl'><head><style>\
        @page { margin: 0 30px }</style></head><body style='margin:0'><div style='width:30px'></div></body></html>";
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    assert_eq!(parsed.dom.laid_out_page_area_width(), None);
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    let mut page = PageBox::new();
    page.width = 60.0;
    page.height = 100.0;
    let _ = raikiri_dom::layout_pages(&mut parsed.dom, &cascade, page);
    assert_eq!(parsed.dom.laid_out_page_area_width(), Some(0.0));
}

#[test]
fn a_viewport_fixed_box_keeps_its_page_position_on_a_narrower_page_along_the_x_axis() {
    let markup = "<!DOCTYPE html><html style='writing-mode:vertical-rl'><body style='margin:0;background:white'>\
        <div style='width:100px'></div><div style='width:30px'></div>\
        <div style='position:fixed;left:0;top:0;width:10px;height:10px;background:green'></div></body></html>";
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = raikiri_dom::layout_pages(&mut parsed.dom, &cascade, page).unwrap();
    assert_eq!(pages.len(), 2);
    let mut narrow = page;
    narrow.width = 60.0;
    let mut scene = Scene::new();
    crate::paint_single_page_with_origin_and_page_context_named_with_fixed_page_width(
        &mut scene,
        &parsed.dom,
        &cascade,
        narrow,
        pages[1].content_origin_y,
        1,
        2,
        true,
        None,
        None,
        100.0,
    )
    .unwrap();
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        60,
        100,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 60 + x) * 4..][..4];
    // The box stays at the page's left edge; the band's edge shift is not
    // carried onto it.
    assert_eq!(pixel(5, 5), &[0, 128, 0, 255]);
}

/// Lay `markup` out with the Ahem font on `page` and paint page
/// `page_index` into a buffer of that page's size.
fn paint_ahem_page(markup: &str, page: PageBox, page_index: usize) -> Vec<u8> {
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let dir = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../raikiri-dom/tests/data/text-autospace"
    ));
    let collection = raikiri_dom::build_wpt_font_collection(dir).expect("the Ahem layer");
    parsed
        .dom
        .set_font_collection_with_limits(collection, shodo::limits::Limits::default());
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    let pages = raikiri_dom::layout_pages(&mut parsed.dom, &cascade, page).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page_with_origin_and_page_context_named_with_fixed_page_width(
        &mut scene,
        &parsed.dom,
        &cascade,
        page,
        pages[page_index].content_origin_y,
        page_index as u32,
        pages.len() as u32,
        true,
        None,
        None,
        page.width,
    )
    .unwrap();
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |renderer| renderer.append_scene(scene, Affine::IDENTITY),
        page.width as u32,
        page.height as u32,
    )
}

fn square_page(size: f32) -> PageBox {
    let mut page = PageBox::new();
    page.width = size;
    page.height = size;
    page
}

#[test]
fn a_page_along_the_x_axis_leaves_the_boxes_of_the_next_page_out_of_its_margin() {
    // Each box fills one 60px page area; the next page's lies to the left,
    // with its right border across the page's 20px left margin.
    let rgba = paint_ahem_page(
        "<!DOCTYPE html><html style='writing-mode:vertical-rl'><head><style>\
         @page { margin: 0 20px }</style></head><body style='margin:0'>\
         <div style='width:60px;height:10px;background:green'></div>\
         <div style='width:50px;height:10px;border-right:10px solid red'></div></body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..4];
    assert_eq!(pixel(50, 5), &[0, 128, 0, 255]);
    assert_eq!(pixel(15, 5), &[255, 255, 255, 255]);
}

#[test]
fn a_page_along_the_x_axis_paints_the_ink_of_its_lines_past_its_page_area() {
    // The page holds the line; relative positioning moves 5px of its glyph
    // into the right margin, where the page still paints it.
    let rgba = paint_ahem_page(
        "<!DOCTYPE html><html style='writing-mode:vertical-rl'><head><style>\
         @page { margin: 0 20px }</style></head><body style='margin:0'>\
         <div style='font:10px/10px Ahem;color:green'>\
         <span style='position:relative;left:5px'>a</span></div></body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..4];
    assert_eq!(pixel(82, 5), &[0, 128, 0, 255]);
}

#[test]
fn a_page_along_the_x_axis_paints_only_the_lines_it_holds() {
    // Ten 10px lines of one paragraph run over two 60px page areas; the
    // lines of the second page lie to the left of the first page's area.
    let rgba = paint_ahem_page(
        "<!DOCTYPE html><html style='writing-mode:vertical-rl'><head><style>\
         @page { margin: 0 20px }</style></head><body style='margin:0'>\
         <div style='font:10px/10px Ahem;color:green;height:10px'>\
         a a a a a a a a a a</div></body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..4];
    assert_eq!(pixel(75, 5), &[0, 128, 0, 255]);
    assert_eq!(pixel(25, 5), &[0, 128, 0, 255]);
    assert_eq!(pixel(10, 5), &[255, 255, 255, 255]);
}

#[test]
fn a_page_along_the_x_axis_repeats_the_lines_of_fixed_boxes() {
    // A fixed box repeats on every page, so its line paints on the second
    // page too, even from the page's margin where no flow line belongs.
    let rgba = paint_ahem_page(
        "<!DOCTYPE html><html style='writing-mode:vertical-rl'><head><style>\
         @page { margin: 0 20px }</style></head><body style='margin:0'>\
         <div style='position:fixed;top:0;left:-15px;font:10px/10px Ahem;color:green;width:10px;height:10px'>a</div>\
         <div style='width:60px;height:10px'></div>\
         <div style='width:60px;height:10px'></div></body></html>",
        square_page(100.0),
        1,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..4];
    assert_eq!(pixel(10, 5), &[0, 128, 0, 255]);
}

#[test]
fn a_page_along_the_x_axis_leaves_anonymous_cell_borders_beside_its_page_area_out() {
    // A sideways table straddles the page's left margin. The anonymous
    // cell around its text lies wholly in the margin, beside the page area,
    // so the row's red border it carries stays off the page.
    let rgba = paint_ahem_page(
        "<!DOCTYPE html><html style='writing-mode:vertical-rl'><head><style>\
         @page { margin: 0 20px }</style></head><body style='margin:0'>\
         <div style='width:40px;height:10px'></div>\
         <div style='writing-mode:horizontal-tb;display:table;border-collapse:collapse;\
         font:10px/10px Ahem;color:green'><div style='display:table-row;border:4px solid red'>a\
         <div style='display:table-cell;width:20px;height:10px'></div></div></div></body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..4];
    assert_eq!(pixel(5, 5), &[255, 255, 255, 255]);
}

#[test]
fn a_page_along_the_x_axis_keeps_the_body_padding_strip_out_of_its_margins() {
    // The body's red padding strip runs across the flow from its right
    // padding edge; the page paints it across its page area only.
    let rgba = paint_ahem_page(
        "<!DOCTYPE html><html style='writing-mode:vertical-rl'><head><style>\
         @page { margin: 0 20px }</style></head>\
         <body style='margin:0;padding-right:10px;background:red'>\
         <div style='width:60px;height:10px'></div>\
         <div style='width:60px;height:10px'></div></body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..4];
    assert_eq!(pixel(10, 5), &[255, 255, 255, 255]);
    assert_eq!(pixel(90, 5), &[255, 255, 255, 255]);
}

#[test]
fn a_page_along_the_x_axis_leaves_the_grid_of_a_table_beside_it_out_of_its_margin() {
    // The table's caption reaches into the page area, but its grid, with
    // the red border, lies wholly in the page's left margin.
    let rgba = paint_ahem_page(
        "<!DOCTYPE html><html style='writing-mode:vertical-rl'><head><style>\
         @page { margin: 0 20px }</style></head><body style='margin:0'>\
         <div style='width:50px;height:10px'></div>\
         <table style='border-collapse:collapse;border:4px solid red;font:10px/10px Ahem'>\
         <caption style='width:10px;color:green'>a</caption>\
         <tr><td style='width:12px;height:20px;padding:0'></td></tr></table></body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..4];
    assert_eq!(pixel(22, 9), &[0, 128, 0, 255]);
    assert_eq!(pixel(5, 1), &[255, 255, 255, 255]);
}

#[test]
fn a_page_along_the_x_axis_keeps_the_lines_of_a_sideways_paragraph_together() {
    // The horizontal paragraph is centered on the page area, so its short
    // line goes with it into the page's left margin.
    let rgba = paint_ahem_page(
        "<!DOCTYPE html><html style='writing-mode:vertical-rl'><head><style>\
         @page { margin: 0 20px }</style></head><body style='margin:0'>\
         <div style='width:30px;height:10px'></div>\
         <div style='writing-mode:horizontal-tb;width:40px;font:10px/10px Ahem;color:green'>a</div>\
         </body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..4];
    assert_eq!(pixel(15, 5), &[0, 128, 0, 255]);
}

#[test]
fn a_page_along_the_x_axis_keeps_the_lines_of_a_turned_sideways_paragraph_together() {
    // Turned a quarter, the horizontal paragraph's lines fan out along x,
    // but they all go with its center on the page area.
    let rgba = paint_ahem_page(
        "<!DOCTYPE html><html style='writing-mode:vertical-rl'><head><style>\
         @page { margin: 0 20px }</style></head><body style='margin:0'>\
         <div style='width:30px;height:10px'></div>\
         <div style='writing-mode:horizontal-tb;width:40px;height:60px;transform:rotate(90deg);\
         font:10px/10px Ahem;color:green'>a<br>a<br>a<br>a<br>a<br>a</div>\
         </body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..4];
    assert_eq!(pixel(10, 15), &[0, 128, 0, 255]);
}

#[test]
fn a_page_along_the_x_axis_leaves_absolute_boxes_beside_it_out_of_its_margin() {
    // The bordered absolute box with an in-flow child lies wholly in the
    // page's left margin, so no continuation of it paints there.
    let rgba = paint_ahem_page(
        "<!DOCTYPE html><html style='writing-mode:vertical-rl'><head><style>\
         @page { margin: 0 20px }</style></head><body style='margin:0'>\
         <div style='width:60px;height:10px'></div>\
         <div style='position:absolute;left:-18px;top:0;width:10px;height:40px;\
         border:3px solid red;background:red'><div style='width:10px;height:10px'></div></div>\
         </body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..4];
    assert_eq!(pixel(3, 1), &[255, 255, 255, 255]);
}

fn flow_band(right_to_left: bool, root_transform: Affine) -> super::FlowBand {
    super::FlowBand {
        left: 20.0,
        right: 80.0,
        right_to_left,
        root_transform,
    }
}

#[test]
fn flow_band_membership_handles_empty_and_unbounded_boxes() {
    let band = flow_band(true, Affine::IDENTITY);
    // An empty box belongs to the page whose page area holds it, edges
    // included.
    assert!(band.holds_box(Affine::IDENTITY, (20.0, 0.0, 0.0, 10.0)));
    assert!(!band.holds_box(Affine::IDENTITY, (10.0, 0.0, 0.0, 10.0)));
    // A box without finite edges belongs to no page.
    assert!(!band.holds_box(Affine::IDENTITY, (f32::INFINITY, 0.0, 10.0, 10.0)));
    // A box that ends at the page area's edge belongs to the page beside it.
    assert!(!band.holds_box(Affine::IDENTITY, (-40.0, 0.0, 60.0, 10.0)));
    // A box narrower than the rounding allowance keeps its overlap.
    assert!(band.holds_box(Affine::IDENTITY, (20.0, 0.0, 0.005, 10.0)));
    assert!(!band.holds_box(Affine::IDENTITY, (19.995, 0.0, 0.005, 10.0)));
    // One centered on the edge between two pages stays on both.
    assert!(band.holds_box(Affine::IDENTITY, (19.995, 0.0, 0.01, 10.0)));
    assert!(band.holds_box(Affine::IDENTITY, (79.995, 0.0, 0.01, 10.0)));
}

#[test]
fn flow_band_membership_applies_the_root_transform() {
    // The root element's transform moves its boxes and lines onto the page.
    let band = flow_band(true, Affine::translate((50.0, 0.0)));
    assert!(band.holds_box(Affine::IDENTITY, (-20.0, 0.0, 10.0, 10.0)));
    assert!(!band.holds_box(Affine::IDENTITY, (40.0, 0.0, 10.0, 10.0)));
    assert!(band.holds_line_center(Affine::IDENTITY, kurbo::Point::new(-20.0, 5.0)));
    assert!(!band.holds_line_center(Affine::IDENTITY, kurbo::Point::new(40.0, 5.0)));
    assert!(!band.holds_line_center(Affine::IDENTITY, kurbo::Point::new(f64::NAN, 5.0)));
}

#[test]
fn a_line_centered_on_a_page_boundary_belongs_to_the_page_starting_there() {
    // Right to left, a page starts at its right edge and ends at its left
    // edge, so it holds the line centered on its right edge only.
    let rl = flow_band(true, Affine::IDENTITY);
    assert!(rl.holds_line_center(Affine::IDENTITY, kurbo::Point::new(80.0, 5.0)));
    assert!(!rl.holds_line_center(Affine::IDENTITY, kurbo::Point::new(20.0, 5.0)));
    // Left to right, a page starts at its left edge.
    let lr = flow_band(false, Affine::IDENTITY);
    assert!(lr.holds_line_center(Affine::IDENTITY, kurbo::Point::new(20.0, 5.0)));
    assert!(!lr.holds_line_center(Affine::IDENTITY, kurbo::Point::new(80.0, 5.0)));
}

/// The low and high ends, along `vertical`'s axis, of the border-image tiles
/// one inline piece paints without a joined box.
fn inline_border_image_tile_ends(
    vertical: bool,
    has_start_edge: bool,
    has_end_edge: bool,
) -> Vec<(f64, f64)> {
    use kurbo::Shape;
    let mut document = Document::new();
    let span = document.append_element(
        Some(document.root_index()),
        "span",
        Some("border:5px solid blue;border-image:linear-gradient(lime,lime) 1"),
    );
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let rect = raikiri_dom::BoxRect {
        x: 0.0,
        y: 0.0,
        width: 40.0,
        height: 40.0,
    };
    let piece = raikiri_dom::InlineBoxPiece {
        node: span,
        line: 0,
        border_box: rect,
        content_box: rect,
        has_start_edge,
        has_end_edge,
        parent: None,
        source_container: None,
        source_owner: None,
    };
    let writing_mode = if vertical {
        shodo::geometry::WritingMode::VerticalRl
    } else {
        shodo::geometry::WritingMode::HorizontalTb
    };
    let mut scene = Scene::new();
    paint_inline_box(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &cascade.computed[span],
        &piece,
        false,
        None,
        InlineProgression::new(writing_mode, false),
        0.0,
        0.0,
        None,
        &mut Vec::new(),
        Affine::IDENTITY,
        None,
        None,
    );
    scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) => {
                let bounds = fill
                    .transform
                    .transform_rect_bbox(fill.shape.bounding_box());
                Some(if vertical {
                    (bounds.y0, bounds.y1)
                } else {
                    (bounds.x0, bounds.x1)
                })
            }
            _ => None,
        })
        .collect()
}

#[test]
fn an_inline_piece_without_a_joined_box_cuts_its_border_image_along_its_axis() {
    for vertical in [false, true] {
        // A whole box has corner tiles at both ends of the axis.
        let whole = inline_border_image_tile_ends(vertical, true, true);
        assert!(whole.iter().any(|&(low, _)| low >= 35.0), "{whole:?}");
        assert!(whole.iter().any(|&(_, high)| high <= 5.0), "{whole:?}");
        // The first piece of a broken box has none at its end ...
        let first = inline_border_image_tile_ends(vertical, true, false);
        assert!(!first.is_empty());
        assert!(first.iter().all(|&(low, _)| low < 35.0), "{first:?}");
        // ... and the last none at its start.
        let last = inline_border_image_tile_ends(vertical, false, true);
        assert!(!last.is_empty());
        assert!(last.iter().all(|&(_, high)| high > 5.0), "{last:?}");
    }
}

#[test]
fn root_and_body_decorations_use_their_actual_border_boxes() {
    for display in ["block", "contents"] {
        for (transform, shift) in [("none", 0), ("translateX(5px)", 5)] {
            let markup = format!(
                "<!doctype html><style>html{{display:{display};margin:10px;padding:5px;border:2px solid red;width:120px;height:100px;background:white;transform:{transform}}}body{{display:block;margin:20px;padding:3px;border:1px solid blue;width:40px;height:30px;background:green}}</style><body></body>"
            );
            let pixels = paint_ahem_page(&markup, square_page(200.0), 0);
            let pixel = |x: usize, y: usize| &pixels[(y * 200 + x) * 4..(y * 200 + x) * 4 + 4];
            // Root border starts at its 10px margin; the body's border starts
            // 2px border + 5px padding + 20px margin further inside it.
            assert_eq!(
                pixel(10 + shift, 10),
                &[255, 0, 0, 255],
                "root {display} {transform}"
            );
            assert_eq!(
                pixel(37 + shift, 40),
                &[0, 0, 255, 255],
                "body border {display} {transform}"
            );
            assert_eq!(
                pixel(42 + shift, 42),
                &[0, 128, 0, 255],
                "body background {display} {transform}"
            );
            assert_eq!(
                pixel(30 + shift, 40),
                &[255, 255, 255, 255],
                "body margin {display} {transform}"
            );
            assert_eq!(
                pixel(143 + shift, 60),
                &[255, 0, 0, 255],
                "root width {display} {transform}"
            );
            assert_eq!(
                pixel(150 + shift, 60),
                &[255, 255, 255, 255],
                "outside root {display} {transform}"
            );
        }
    }
}

/// Spell out the pixels of a row or column: `B` for blue, `R` for red, `.`
/// for white and `?` for anything else.
fn spell_pixels<'a>(pixels: impl Iterator<Item = &'a [u8]>) -> String {
    pixels
        .map(|px| match px {
            [0, 0, 255, 255] => 'B',
            [255, 0, 0, 255] => 'R',
            [255, 255, 255, 255] => '.',
            _ => '?',
        })
        .collect()
}

/// Paint `markup` on a 100px page and spell out row `y`.
fn background_clip_row(markup: &str, y: usize) -> String {
    let rgba = paint_ahem_page(markup, square_page(100.0), 0);
    spell_pixels(rgba[y * 100 * 4..(y + 1) * 100 * 4].chunks_exact(4))
}

/// Paint `markup` on a 100px page and spell out column `x`.
fn background_clip_column(markup: &str, x: usize) -> String {
    let rgba = paint_ahem_page(markup, square_page(100.0), 0);
    spell_pixels((0..100).map(|y| &rgba[(y * 100 + x) * 4..(y * 100 + x + 1) * 4]))
}

/// Spell out a row from `(char, count)` runs.
fn row_of(runs: &[(char, usize)]) -> String {
    runs.iter()
        .flat_map(|&(c, n)| std::iter::repeat_n(c, n))
        .collect()
}

#[test]
fn a_vertical_cell_in_a_horizontal_table_paints_every_background_layer_across_its_column() {
    // The second row widens the column to 80px. Alignment space is part of
    // the cell's content box, so with no padding or border every clip box
    // spans the whole column, whatever the cell's writing mode.
    let row = |background: &str| {
        background_clip_row(
            &format!(
                "<!DOCTYPE html><html><body style='margin:0;background:white'>\
                 <table style='border-spacing:0'><tr>\
                 <td style='padding:0;writing-mode:vertical-lr;background:{background}'>\
                 <div style='width:20px;height:20px'></div></td></tr>\
                 <tr><td style='padding:0'><div style='width:80px;height:5px'></div></td></tr>\
                 </table></body></html>"
            ),
            15,
        )
    };
    assert_eq!(
        row("linear-gradient(blue,blue) content-box"),
        row_of(&[('B', 80), ('.', 20)])
    );
    assert_eq!(
        row("linear-gradient(blue,blue) content-box, linear-gradient(red,red) border-box"),
        row_of(&[('B', 80), ('.', 20)])
    );
    assert_eq!(
        row("linear-gradient(red,red) border-box, linear-gradient(blue,blue) content-box"),
        row_of(&[('R', 80), ('.', 20)])
    );
}

#[test]
fn a_cell_content_box_background_spans_the_room_its_alignment_spreads() {
    // The row is 80px high and the content of the first cell 20px. Whatever
    // the vertical alignment, the room around the content is part of the
    // content box: it runs from the top padding to the bottom padding.
    for align in ["baseline", "top", "middle", "bottom"] {
        let column = background_clip_column(
            &format!(
                "<!DOCTYPE html><html><body style='margin:0;background:white'>\
                 <table style='border-spacing:0'><tr>\
                 <td style='padding:3px 0 7px;vertical-align:{align};\
                 background:linear-gradient(blue,blue) content-box'>\
                 <div style='width:20px;height:20px'></div></td>\
                 <td style='padding:0'><div style='width:5px;height:80px'></div></td></tr>\
                 </table></body></html>"
            ),
            5,
        );
        assert_eq!(
            column,
            row_of(&[('.', 3), ('B', 70), ('.', 27)]),
            "vertical-align: {align}"
        );
    }
}

#[test]
fn a_vertical_cell_content_box_background_spans_the_room_its_alignment_spreads() {
    // The cell is 80px wide: 10px of padding on the left, 6px on the right,
    // and 20px of content. The content box is the cell less that padding for
    // each alignment and each writing mode.
    for mode in ["vertical-lr", "vertical-rl"] {
        for align in ["baseline", "top", "middle", "bottom"] {
            let row = background_clip_row(
                &format!(
                    "<!DOCTYPE html><html><body style='margin:0;background:white'>\
                     <table style='border-spacing:0'><tr>\
                     <td style='padding:0 6px 0 10px;writing-mode:{mode};vertical-align:{align};\
                     background:linear-gradient(blue,blue) content-box'>\
                     <div style='width:20px;height:20px'></div></td></tr>\
                     <tr><td style='padding:0'><div style='width:80px;height:5px'></div></td></tr>\
                     </table></body></html>"
                ),
                15,
            );
            assert_eq!(
                row,
                row_of(&[('.', 10), ('B', 64), ('.', 26)]),
                "{mode}, vertical-align: {align}"
            );
        }
    }
}

#[test]
fn a_cell_in_a_vertical_table_clips_each_background_layer_to_its_own_box() {
    // The vertical table is as wide as its cell: the 4px border and 8px
    // padding on the left, the child's 20px, then the padding and the 2px
    // right border. The content box is the child's 20px; the padding box runs
    // to the right border; the page is white beyond the 40px table.
    let row = |background: &str| {
        background_clip_row(
            &format!(
                "<!DOCTYPE html><html><body style='margin:0;background:white'>\
                 <table style='writing-mode:vertical-lr;border-spacing:0'><tr>\
                 <td style='padding:5px 6px 7px 8px;border:solid black;\
                 border-width:1px 2px 3px 4px;vertical-align:baseline;background:{background}'>\
                 <div style='width:20px;height:20px'></div></td></tr></table></body></html>"
            ),
            15,
        )
    };
    assert_eq!(
        row("linear-gradient(blue,blue) content-box"),
        row_of(&[('?', 4), ('.', 8), ('B', 20), ('.', 6), ('?', 2), ('.', 60)])
    );
    assert_eq!(
        row("linear-gradient(blue,blue) content-box, linear-gradient(red,red) border-box"),
        row_of(&[('?', 4), ('R', 8), ('B', 20), ('R', 6), ('?', 2), ('.', 60)])
    );
    assert_eq!(
        row("linear-gradient(red,red) border-box, linear-gradient(blue,blue) content-box"),
        row_of(&[('?', 4), ('R', 34), ('?', 2), ('.', 60)])
    );
}

/// The page-space bounds of every clip layer the scene pushes.
fn clip_layer_bounds(scene: &Scene) -> Vec<Rect> {
    scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::PushClipLayer(clip) => Some(
                clip.transform
                    .transform_rect_bbox(kurbo::Shape::bounding_box(&clip.clip)),
            ),
            _ => None,
        })
        .collect()
}

/// Lay `markup` out on one 800x600 page with the Ahem font and paint it for
/// a raster output of `device_scale` device pixels per CSS pixel, or for a
/// vector output with `None`.
fn paged_scene(markup: &str, device_scale: Option<f32>) -> Scene {
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    parsed.dom.set_font_collection(
        raikiri_dom::build_wpt_font_collection(std::path::Path::new(FONT_DIR)).expect("collection"),
    );
    let mut options = raikiri_style::CascadeOptions::default();
    options.border_width_device_scale = device_scale;
    let cascade = raikiri_html::build_cascaded_with_options(
        &parsed,
        &raikiri_style::MediaContext::default(),
        &raikiri_style::PageContextQuery::default(),
        &[],
        &options,
    )
    .expect("the cascade succeeds");
    let mut page = PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    raikiri_dom::layout_pages(&mut parsed.dom, &cascade, page).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page_with_origin_and_page(
        &mut scene,
        &parsed.dom,
        &cascade,
        page,
        0.0,
        0,
        1,
        false,
    )
    .unwrap();
    scene
}

const CLOSED: OpenBlockEdges = OpenBlockEdges {
    top: false,
    bottom: false,
};

#[test]
fn a_column_clip_grows_outward_across_the_columns_only() {
    let clip = Rect::new(274.5, 8.5, 525.25, 88.25);
    assert_eq!(
        snap_column_clip_outward(clip, Some(DeviceGrid::uniform(1.0)), CLOSED),
        Rect::new(274.0, 8.5, 526.0, 88.25)
    );
    // Whole device pixels at 2 per CSS pixel, 0.5 device pixel in.
    assert_eq!(
        snap_column_clip_outward(
            Rect::new(274.5, 8.5, 525.3, 88.25),
            Some(DeviceGrid::new(2.0, 0.5, 2.0, 0.5)),
            CLOSED
        ),
        Rect::new(274.25, 8.5, 525.75, 88.25)
    );
    // A mirrored grid grows the same device pixels outward.
    assert_eq!(
        snap_column_clip_outward(clip, Some(DeviceGrid::new(-1.0, 800.0, 1.0, 0.0)), CLOSED),
        Rect::new(274.0, 8.5, 526.0, 88.25)
    );
    // Without a grid, or with one that cannot place the edges, it is exact.
    assert_eq!(snap_column_clip_outward(clip, None, CLOSED), clip);
    assert_eq!(
        snap_column_clip_outward(clip, Some(DeviceGrid::uniform(0.0)), CLOSED),
        clip
    );
}

#[test]
fn a_column_clip_grows_outward_at_the_block_edges_no_other_fragment_lies_behind() {
    let clip = Rect::new(274.0, 80.25, 526.0, 96.25);
    let grid = Some(DeviceGrid::uniform(1.0));
    let open = |top, bottom| OpenBlockEdges { top, bottom };
    assert_eq!(
        snap_column_clip_outward(clip, grid, open(true, true)),
        Rect::new(274.0, 80.0, 526.0, 97.0)
    );
    // Only the top edge of the first fragment, or the bottom edge of the
    // last, grows: the other edge is where the box continues.
    assert_eq!(
        snap_column_clip_outward(clip, grid, open(true, false)),
        Rect::new(274.0, 80.0, 526.0, 96.25)
    );
    assert_eq!(
        snap_column_clip_outward(clip, grid, open(false, true)),
        Rect::new(274.0, 80.25, 526.0, 97.0)
    );
    // An edge on a device pixel stays where it is.
    assert_eq!(
        snap_column_clip_outward(Rect::new(0.0, 80.0, 10.0, 96.0), grid, open(true, true)),
        Rect::new(0.0, 80.0, 10.0, 96.0)
    );
    // Whole device pixels at 2 per CSS pixel, 0.5 device pixel in.
    let doubled = Some(DeviceGrid::new(2.0, 0.5, 2.0, 0.5));
    assert_eq!(
        snap_column_clip_outward(Rect::new(0.0, 80.3, 10.0, 96.3), doubled, open(true, true)),
        Rect::new(-0.25, 80.25, 10.25, 96.75)
    );
    // A mirrored grid grows the same device pixels outward, so the css top
    // edge moves to the larger device coordinate.
    let mirrored = Some(DeviceGrid::new(1.0, 0.0, -1.0, 600.0));
    assert_eq!(
        snap_column_clip_outward(clip, mirrored, open(true, true)),
        Rect::new(274.0, 80.0, 526.0, 97.0)
    );
    // A grid that places the columns but not the block edges leaves the
    // open edges exact.
    let flat = Some(DeviceGrid::new(1.0, 0.0, 0.0, 0.0));
    assert_eq!(snap_column_clip_outward(clip, flat, open(true, true)), clip);
    // Without a grid it stays exact.
    assert_eq!(snap_column_clip_outward(clip, None, open(true, true)), clip);
}

#[test]
fn only_the_outer_block_edges_of_a_box_broken_across_columns_are_open() {
    let fragment = |fragment_index, fragment_count| raikiri_dom::LayoutFragment {
        node_id: 1,
        parent: None,
        fragmentainer: fragment_index,
        rect: raikiri_dom::FragmentRect {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        },
        fragmentainer_clip: None,
        fragment_index,
        fragment_count,
        line_start: None,
        line_end: None,
    };
    let edges = |index, count| {
        let open = OpenBlockEdges::of(&fragment(index, count));
        (open.top, open.bottom)
    };
    // A box in one column has no neighbour behind either edge.
    assert_eq!(edges(0, 1), (true, true));
    // Broken across columns, the first fragment keeps its break edge exact at
    // the bottom, the last at the top, and a middle one at both.
    assert_eq!(edges(0, 3), (true, false));
    assert_eq!(edges(1, 3), (false, false));
    assert_eq!(edges(2, 3), (false, true));
}

#[test]
fn an_orthogonal_flow_in_a_column_is_clipped_by_the_same_column_edges() {
    // The wrapper's own writing mode is vertical, but the columns its box is
    // clipped to are still side by side: the left and right edges grow
    // outward and the edge where the flow breaks into the next column keeps
    // its fractional position (17.6px lines). The clip cuts only what the
    // wrapper paints of itself, its background, in the first column.
    let markup = "<!DOCTYPE html><style>.c{columns:3;column-fill:auto;height:5em;orphans:3;widows:3;font:16px/1.1 Ahem}.v{writing-mode:vertical-rl;background:silver}</style><body><div class=c><div>a<br>b<br>c<br></div><div class=v><div>d<br>e<br>f<br>g<br>h<br>i<br>j<br></div></div></div></body>";
    let clips = clip_layer_bounds(&paged_scene(markup, Some(1.0)));
    assert_eq!(clips.len(), 1, "one clip for the box of the wrapper");
    let clip = clips[0];
    assert_eq!((clip.x0.fract(), clip.x1.fract()), (0.0, 0.0), "{clip:?}");
    assert_ne!(clip.y1.fract(), 0.0, "{clip:?}");
}

/// Three columns of 250.67px, the paragraph in the second starting where the
/// first ends, inside `wrapper_style`.
fn columns_in(wrapper_style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>.c{{columns:3;column-fill:auto;height:5em;orphans:3;widows:3;font:16px/1 Ahem}}</style><body><div style='{wrapper_style}'><div class=c><div>a<br>b<br>c<br></div><div><div>d<br>e<br>f<br>g<br>h<br>i<br>j<br></div></div></div></div></body>"
    )
}

#[test]
fn a_column_clip_under_a_scaled_ancestor_grows_by_less_than_a_device_pixel() {
    let exact = clip_layer_bounds(&paged_scene(&columns_in("transform:scale(3)"), None));
    let snapped = clip_layer_bounds(&paged_scene(&columns_in("transform:scale(3)"), Some(1.0)));
    assert_eq!(exact.len(), 2);
    assert_eq!(snapped.len(), 2);
    for (exact, snapped) in exact.iter().zip(&snapped) {
        for (exact, snapped, outward) in [(exact.x0, snapped.x0, -1.0), (exact.x1, snapped.x1, 1.0)]
        {
            assert!(
                (snapped - snapped.round()).abs() < 1e-6,
                "{snapped} is not on a device pixel"
            );
            let growth = (snapped - exact) * outward;
            assert!((0.0..1.0).contains(&growth), "grew by {growth} pixels");
        }
    }
}

#[test]
fn a_column_clip_keeps_its_exact_edges_for_a_vector_output_and_a_rotation() {
    let vector = clip_layer_bounds(&paged_scene(&columns_in("transform:scale(3)"), None));
    assert_eq!(vector.len(), 2);
    assert!(
        vector.iter().any(|clip| clip.x0.fract() != 0.0),
        "{vector:?}"
    );
    let rotated = columns_in("transform:rotate(10deg)");
    assert_eq!(
        clip_layer_bounds(&paged_scene(&rotated, Some(1.0))),
        clip_layer_bounds(&paged_scene(&rotated, None))
    );
}

#[test]
fn a_fragment_clip_on_a_fractional_column_edge_does_not_dim_the_first_ink_column() {
    // Three columns of 250.67px at x = 8, 274.67 and 541.33. The paragraph in
    // the wrapper starts in the second column and breaks into the third,
    // where each piece of it is clipped to the column; a paragraph directly
    // in the multicol container is not. Both must paint the same pixels.
    let page = |lines: &str| {
        format!(
            "<!DOCTYPE html><style>.c{{columns:3;column-fill:auto;height:5em;orphans:3;widows:3;font:16px/1 Ahem}}</style><body><div class=c><div>a<br>b<br>c<br></div>{lines}</div></body>"
        )
    };
    let rows = "d<br>e<br>f<br>g<br>h<br>i<br>j<br>";
    let wrapped = paged_scene(&page(&format!("<div><div>{rows}</div></div>")), Some(1.0));
    let direct = paged_scene(&page(&format!("<div>{rows}</div>")), Some(1.0));
    let clips = clip_layer_bounds(&wrapped);
    assert_eq!(
        clips.len(),
        2,
        "one clip for each column the paragraph is in"
    );
    for clip in clips {
        assert_eq!((clip.x0.fract(), clip.x1.fract()), (0.0, 0.0), "{clip:?}");
    }
    let raster = |scene: Scene| {
        anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |renderer| renderer.append_scene(scene, Affine::IDENTITY),
            800,
            600,
        )
    };
    assert!(
        raster(wrapped) == raster(direct),
        "the wrapped paragraph paints differently from the direct one"
    );
}

#[test]
fn programmatic_fixed_comparison_insets_resolve_against_the_page_area() {
    let mut values = gradient_tests::computed_for("width:min(30px,calc(10px + 5%))");
    values.position = PositionValue::Fixed;
    values.left = values.width.clone();
    assert_eq!(
        fixed_position_px(
            &values,
            &BoxLayout::new(),
            (8.0, 48.0),
            0.0,
            false,
            800.0,
            1000.0,
            200.0,
            100.0
        ),
        Some((20.0, 1048.0))
    );
}

#[test]
fn collapsed_block_borders_keep_full_paint_width_outside_the_logical_cell() {
    let rgba = paint_ahem_page(
        "<!doctype html><html><body style='margin:0'><table style='border-collapse:collapse'><tr style='visibility:collapse'><td style='padding:0;width:100px;height:40px;border:2px solid black;border-bottom:10px solid black'></td></tr><tr><td style='padding:0;width:100px;height:20px;border:2px solid black;vertical-align:top;background:red'><div style='height:1px;background:lime'></div></td></tr><tr><td style='padding:0;width:100px;height:10px;border:2px solid black;background:red'></td></tr></table></body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..3];
    for y in 0..6 {
        assert_eq!(pixel(20, y), &[0, 0, 0]);
    }
    assert_eq!(pixel(20, 6), &[0, 255, 0]);
    assert_eq!(pixel(20, 7), &[255, 0, 0]);
    assert_eq!(pixel(20, 26), &[0, 0, 0]);
    assert_eq!(pixel(20, 28), &[255, 0, 0]);
    assert_eq!(pixel(20, 40), &[255, 255, 255]);
}

#[test]
fn a_centered_border_is_not_covered_by_its_content_box_background() {
    let rgba = paint_ahem_page(
        "<!doctype html><html><body style='margin:0'><table style='border-collapse:collapse'><tr><td style='padding:0;width:20px;height:10px;border:4px solid red;background:red;background-clip:content-box'></td></tr></table></body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..3];
    assert_eq!(pixel(10, 0), &[255, 0, 0]);
    for y in [4, 5, 12, 13] {
        assert_eq!(pixel(10, y), &[255, 0, 0]);
    }
    assert_eq!(pixel(10, 17), &[255, 0, 0]);
    assert_eq!(pixel(10, 18), &[255, 255, 255]);
}

#[test]
fn an_anonymous_cell_centers_its_block_border_without_moving_its_text() {
    let rgba = paint_ahem_page(
        "<!doctype html><html><body style='margin:0'><div style='display:table;border-collapse:collapse;font:10px/10px Ahem;color:black'><div style='display:table-row;border:4px solid red'>a</div></div></body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..3];
    assert_eq!(pixel(9, 2), &[255, 0, 0]);
    assert_eq!(pixel(9, 5), &[0, 0, 0]);
    assert_eq!(pixel(9, 16), &[255, 0, 0]);
}

#[test]
fn a_centered_cell_border_can_reach_the_page_before_its_logical_box() {
    let rgba = paint_ahem_page(
        "<!doctype html><html><body style='margin:0'><table style='position:absolute;top:98px;left:0;border-collapse:collapse'><tr><td style='padding:0;width:40px;height:10px;border:4px solid red'></td></tr></table></body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..3];
    assert_eq!(pixel(20, 97), &[255, 255, 255]);
    assert_eq!(pixel(20, 98), &[255, 0, 0]);
    assert_eq!(pixel(20, 99), &[255, 0, 0]);
}

#[test]
fn a_row_moved_to_the_next_page_takes_its_half_of_the_collapsed_line() {
    // The second row ends at y=85, where the 10px blue line between it and
    // the third row is centered. The third row, whose cell avoids a break
    // inside it, does not fit and starts the next page: the upper half of the line stays below the second row, and
    // the lower half moves to the top of the next page.
    // White space between the tags is not a cell and moves nothing.
    let markup = "<!doctype html><html><body style='margin:0'><table style='border-collapse:collapse'>\n<tbody style='border:10px solid lime'>\n<tr>\n<td style='padding:0;width:40px;height:30px'></td>\n</tr>\n</tbody>\n<tbody style='border:10px solid blue'>\n<tr>\n<td style='padding:0;width:40px;height:30px'></td>\n</tr>\n</tbody>\n<tbody style='border:10px solid yellow'>\n<tr>\n<td style='padding:0;width:40px;height:30px;break-inside:avoid'></td>\n</tr>\n</tbody>\n</table></body></html>";
    let first = paint_ahem_page(markup, square_page(100.0), 0);
    let pixel = |rgba: &[u8], x: usize, y: usize| rgba[(y * 100 + x) * 4..][..3].to_vec();
    assert_eq!(pixel(&first, 20, 82), [0, 0, 255]);
    assert_eq!(pixel(&first, 20, 87), [255, 255, 255]);
    assert_eq!(pixel(&first, 20, 97), [255, 255, 255]);
    let second = paint_ahem_page(markup, square_page(100.0), 1);
    assert_eq!(pixel(&second, 20, 2), [0, 0, 255]);
    assert_eq!(pixel(&second, 20, 7), [255, 255, 255]);
}

#[test]
fn a_row_span_stops_at_its_row_group_when_the_collapsed_line_splits() {
    // The blue cells span more rows than their row group holds: they end
    // with the group, so the line below them splits where the next group,
    // whose cell avoids a break inside it, moves to the next page, as it
    // does for a cell spanning one row.
    for rowspan in ["2", "0"] {
        let markup = format!(
            "<!doctype html><html><body style='margin:0'><table style='border-collapse:collapse'><tbody style='border:10px solid lime'><tr><td style='padding:0;width:40px;height:30px'></td></tr></tbody><tbody style='border:10px solid blue'><tr><td rowspan='{rowspan}' style='padding:0;width:40px;height:30px'></td></tr></tbody><tbody style='border:10px solid yellow'><tr><td style='padding:0;width:40px;height:30px;break-inside:avoid'></td></tr></tbody></table></body></html>"
        );
        let first = paint_ahem_page(&markup, square_page(100.0), 0);
        let pixel = |rgba: &[u8], x: usize, y: usize| rgba[(y * 100 + x) * 4..][..3].to_vec();
        assert_eq!(pixel(&first, 20, 82), [0, 0, 255], "rowspan={rowspan}");
        assert_eq!(pixel(&first, 20, 87), [255, 255, 255], "rowspan={rowspan}");
        let second = paint_ahem_page(&markup, square_page(100.0), 1);
        assert_eq!(pixel(&second, 20, 2), [0, 0, 255], "rowspan={rowspan}");
        assert_eq!(pixel(&second, 20, 7), [255, 255, 255], "rowspan={rowspan}");
    }
}

#[test]
fn an_empty_row_on_one_page_leaves_the_collapsed_lines_around_it_whole() {
    // The empty row has a height but no cells: no break separates the rows
    // around it, so both lines keep their full 10px.
    let markup = "<!doctype html><html><body style='margin:0'><table style='border-collapse:collapse'><tr><td style='padding:0;width:40px;height:20px;border:10px solid blue'></td></tr><tr style='height:20px'></tr><tr><td style='padding:0;width:40px;height:20px;border:10px solid lime'></td></tr></table></body></html>";
    let rgba = paint_ahem_page(markup, square_page(200.0), 0);
    let column = |y: usize| rgba[(y * 200 + 20) * 4..][..3].to_vec();
    // The blue cell's bottom line ends 10px below its 20px of content, and
    // the lime cell's top line starts 20px further down.
    let blue: Vec<usize> = (0..120).filter(|&y| column(y) == [0, 0, 255]).collect();
    let lime: Vec<usize> = (0..120).filter(|&y| column(y) == [0, 255, 0]).collect();
    assert_eq!(blue.len(), 20, "{blue:?}");
    assert_eq!(lime.len(), 20, "{lime:?}");
}

#[test]
fn an_anonymous_row_moved_to_the_next_page_takes_its_half_of_the_collapsed_line() {
    let markup = "<!doctype html><html><body style='margin:0'><div style='display:table;border-collapse:collapse;font:30px/30px Ahem;color:white'><div style='display:table-row;border:10px solid lime'>a</div><div style='display:table-row;border:10px solid blue'>a</div><div style='display:table-row;border:10px solid yellow'>a</div></div></body></html>";
    let first = paint_ahem_page(markup, square_page(100.0), 0);
    let pixel = |rgba: &[u8], x: usize, y: usize| rgba[(y * 100 + x) * 4..][..3].to_vec();
    assert_eq!(pixel(&first, 2, 82), [0, 0, 255]);
    assert_eq!(pixel(&first, 2, 87), [255, 255, 255]);
    assert_eq!(pixel(&first, 2, 97), [255, 255, 255]);
    // The lower half of the line starts the next page.
    let second = paint_ahem_page(markup, square_page(100.0), 1);
    assert_ne!(pixel(&second, 2, 2), [255, 255, 255]);
}

#[test]
fn an_anonymous_cell_border_can_reach_the_page_before_its_logical_box() {
    let rgba = paint_ahem_page(
        "<!doctype html><html><body style='margin:0'><div style='position:absolute;top:98px;left:0;display:table;border-collapse:collapse;font:10px/10px Ahem'><div style='display:table-row;border:4px solid red'>a</div></div></body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..3];
    assert_eq!(pixel(9, 97), &[255, 255, 255]);
    assert_eq!(pixel(9, 98), &[255, 0, 0]);
    assert_eq!(pixel(9, 99), &[255, 0, 0]);
}

#[test]
fn centered_cells_use_used_border_insets_for_background_clipping_and_origin() {
    for (clip, first, last) in [("padding-box", 4, 17), ("content-box", 6, 15)] {
        let rgba = paint_ahem_page(
            &format!(
                "<!doctype html><html><body style='margin:0'><table style='border-collapse:collapse'><tr><td style='width:40px;height:10px;padding:2px;border:4px solid black;background:red;background-clip:{clip}'></td></tr></table></body></html>"
            ),
            square_page(100.0),
            0,
        );
        let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..3];
        assert_eq!(pixel(20, first), &[255, 0, 0]);
        assert_eq!(pixel(20, last), &[255, 0, 0]);
        assert_eq!(pixel(20, 0), &[0, 0, 0]);
        assert_eq!(pixel(20, 21), &[0, 0, 0]);
    }
    let rgba = paint_ahem_page(
        "<!doctype html><html><body style='margin:0'><table style='border-collapse:collapse'><tr><td style='width:40px;height:10px;padding:2px;border:4px solid black;background-image:linear-gradient(lime,lime);background-size:100% 2px;background-repeat:no-repeat;background-origin:padding-box;background-clip:padding-box'></td></tr></table></body></html>",
        square_page(100.0),
        0,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..][..3];
    assert_eq!(pixel(20, 4), &[0, 255, 0]);
    assert_eq!(pixel(20, 5), &[0, 255, 0]);
    assert_eq!(pixel(20, 6), &[255, 255, 255]);
}

mod fragment_clip_tests;

#[test]
fn a_formatting_context_box_in_definite_height_columns_paints_its_text_in_its_column() {
    // The columns balance at 15px: the empty box above is cut there, and the
    // box with the text goes whole to the second column, 5px down.
    for display in ["flow-root", "flex", "grid", "table"] {
        let markup = format!(
            "<!doctype html><html><body style='margin:0;font:10px/10px Ahem'><div style='width:200px;columns:2;column-gap:0;height:30px'><div style='height:20px'></div><div style='display:{display}'>xx</div></div></body></html>"
        );
        let rgba = paint_ahem_page(&markup, square_page(200.0), 0);
        let pixel = |x: usize, y: usize| rgba[(y * 200 + x) * 4..][..3].to_vec();
        assert_eq!(pixel(105, 10), [0, 0, 0], "{display}");
        assert_eq!(pixel(115, 10), [0, 0, 0], "{display}");
        assert_eq!(pixel(125, 10), [255, 255, 255], "{display}");
        assert_eq!(pixel(5, 25), [255, 255, 255], "{display}");
    }
}

#[test]
fn an_image_set_background_infers_its_color_from_the_chosen_url() {
    let image = BackgroundImage::DensityUrl {
        url: "blue.png".into(),
        density: ImageDensity::new(2.0).unwrap(),
    };
    assert_eq!(
        effective_background_color(CssColor::TRANSPARENT, &image, CssColor::BLACK),
        Some(CssColor {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        })
    );
}

#[test]
fn painted_comparison_paddings_take_the_used_value_from_layout() {
    // 10% of the 200px containing block beats 3px.
    let scene = transform_markup_scene(
        "<body style='margin:0'><div style='width:200px'><div style='width:20px;height:20px;padding-left:max(3px, 10%);background:green;background-clip:content-box'></div></div>",
    );
    let fill = scene
        .commands
        .iter()
        .rev()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => Some(fill),
            _ => None,
        })
        .expect("content-box background");
    let rect = kurbo::Shape::bounding_box(&fill.shape);
    assert_eq!(fill.transform * rect.origin(), Point::new(20.0, 0.0));
    assert_eq!(rect.size(), kurbo::Size::new(20.0, 20.0));
}

#[test]
fn page_comparison_padding_resolves_against_the_area_edge() {
    let (_document, cascade) = canvas_fixture(
        Some(
            "@page { margin: 5px; padding-left: max(1em, 10%); padding-top: min(-3px, 10%);\
             padding-right: calc(50px + min(-30px, 10%)); padding-bottom: calc(max(3e38px, 1%) + 3e38px) }",
        ),
        None,
    );
    let area = kurbo::Rect::new(0.0, 0.0, 200.0, 100.0);
    let (left, top, right, bottom) = page_padding_widths(&cascade, area);
    // 10% of the 200px wide area beats 1em; the negative top clamps. The
    // comparison sees its negative branch before the sum is range-checked,
    // as page layout does, and an overflowing result counts as zero.
    assert_eq!(left, 20.0);
    assert_eq!(top, 0.0);
    assert_eq!(right, 20.0);
    assert_eq!(bottom, 0.0);
}

#[test]
fn a_blending_margin_box_image_paints_in_an_isolated_group() {
    let mut image =
        margin_box_image(VisualBox::PaddingBox, VisualBox::BorderBox).expect("image layer");
    image.blend_mode = MixBlendMode::Difference;
    let mut margin_box = fixed_margin_box();
    margin_box.background_layers = vec![image];
    struct Red;
    impl raikiri_traits::ImagePixelSource for Red {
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
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_margin_box(
        &crate::walk::ImageBrushCache::default(),
        &mut scene,
        &margin_box,
        &PageBox::new(),
        Some(&Red),
        &mut warnings,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let blends: Vec<Mix> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::PushLayer(layer) => Some(layer.blend.mix),
            _ => None,
        })
        .collect();
    assert_eq!(blends, [Mix::Normal, Mix::Difference]);
    // The color paints inside the isolated group, under the blended image.
    let color = scene
        .commands
        .iter()
        .position(|command| matches!(command, RenderCommand::Fill(_)))
        .expect("the color fills");
    let first_layer = scene
        .commands
        .iter()
        .position(|command| matches!(command, RenderCommand::PushLayer(_)))
        .unwrap();
    assert!(first_layer < color);
}

#[test]
fn a_blending_url_layer_keeps_the_color_inferred_from_its_file_name() {
    let mut parsed = raikiri_html::parse(
        "<body style='margin:0'><div style='width:10px;height:10px;\
         background:url(https://example.test/blue.png);background-blend-mode:multiply'></div>"
            .as_bytes(),
        &raikiri_html::ParseOptions::new(),
    )
    .unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");
    let blue = peniko::Color::from_rgb8(0, 0, 255);
    assert!(
        scene.commands.iter().any(|command| matches!(command,
            RenderCommand::Fill(fill)
                if matches!(fill.brush, anyrender::Paint::Solid(color) if color == blue))),
        "{:?}",
        scene.commands
    );
}

/// The box of a positioned `::before` waits for the end of its layer with
/// the positioned elements, so it paints in stack-level order with them
/// (CSS 2.1 Appendix E step 8, CSS 2.1 §9.9.1): a `z-index: 2` box paints
/// over a later `z-index: 1` sibling.
#[test]
fn a_positioned_pseudo_element_box_paints_in_stack_level_order() {
    let red = Color::from_rgba8(255, 0, 0, 255);
    let green = Color::from_rgba8(0, 128, 0, 255);
    let order = |before_level: i32| {
        let markup = format!(
            "<!DOCTYPE html><style>body{{margin:0}}\
             .a::before{{content:'';position:absolute;z-index:{before_level};top:0;left:0;\
             width:50px;height:50px;background:red}}</style>\
             <body><div style='position:relative'><div class=a></div>\
             <div style='position:absolute;z-index:1;top:0;left:0;width:50px;height:50px;\
             background:green'></div></div></body>"
        );
        paged_scene(&markup, None)
            .commands
            .iter()
            .filter_map(|command| match command {
                RenderCommand::Fill(fill) if fill.brush == red.into() => Some("red"),
                RenderCommand::Fill(fill) if fill.brush == green.into() => Some("green"),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(order(2), ["green", "red"]);
    assert_eq!(order(0), ["red", "green"]);
}

/// The opacity of an out-of-flow `::before` composites its box as a group
/// (CSS Color 4 §3.3).
#[test]
fn an_out_of_flow_pseudo_element_box_paints_inside_its_opacity() {
    let red = Color::from_rgba8(255, 0, 0, 255);
    for style in ["position:absolute", "position:fixed", "float:left"] {
        let markup = format!(
            "<!DOCTYPE html><style>body{{margin:0}}\
             .a::before{{content:'';{style};opacity:0.5;width:50px;height:50px;\
             background:red}}</style><body><div class=a></div></body>"
        );
        let scene = paged_scene(&markup, None);
        let mut alphas = Vec::new();
        let mut red_alphas = Vec::new();
        for command in &scene.commands {
            match command {
                RenderCommand::PushLayer(layer) => alphas.push(layer.alpha),
                RenderCommand::PushClipLayer(_) => alphas.push(1.0),
                RenderCommand::PopLayer => {
                    alphas.pop();
                }
                RenderCommand::Fill(fill) if fill.brush == red.into() => {
                    red_alphas.push(alphas.iter().product::<f32>());
                }
                _ => {}
            }
        }
        assert_eq!(red_alphas, [0.5], "{style}");
    }
}

/// Assert the colors of the pixels `points` of `markup` rendered at
/// 100x100.
fn corner_shape_pixel(markup: &str, points: &[((usize, usize), [u8; 4])]) {
    let scene = transform_markup_scene(markup);
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        100,
    );
    for &((x, y), expected) in points {
        let offset = (y * 100 + x) * 4;
        assert_eq!(
            &rgba[offset..offset + 4],
            &expected,
            "({x}, {y}) in {markup}"
        );
    }
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

#[test]
fn an_overflow_clip_follows_shaped_corners() {
    // A bevel of 50px cuts the corners of a 100px box along x + y = 50.
    corner_shape_pixel(
        "<body style='margin:0'><div style='position:absolute;left:0;top:0;width:100px;height:100px;overflow:clip;border-radius:50px;corner-shape:bevel'><div style='width:100px;height:100px;background:green'></div></div></body>",
        &[((20, 20), WHITE), ((30, 30), GREEN), ((50, 2), GREEN)],
    );
}

#[test]
fn an_overflow_clip_follows_shaped_corners_inside_wide_borders() {
    // Borders as wide as the radii leave the padding edge no conventional
    // radii, yet the bevel moved 20px inwards cuts it along x + y = 20 + 20 *
    // sqrt(2).
    corner_shape_pixel(
        "<body style='margin:0'><div style='position:absolute;left:0;top:0;width:60px;height:60px;border:20px solid transparent;overflow:hidden;border-radius:20px;corner-shape:bevel'><div style='width:60px;height:60px;background:green'></div></div></body>",
        &[((22, 22), WHITE), ((27, 27), GREEN), ((50, 22), GREEN)],
    );
}

#[test]
fn a_spread_shadow_follows_shaped_corners() {
    // The shadow is the bevel of the box moved outwards by the spread along
    // its normal: the box's cut lies along x + y = 75, the shadow's along
    // x + y = 75 - 10 * sqrt(2).
    corner_shape_pixel(
        "<body style='margin:0'><div style='position:absolute;left:25px;top:25px;width:50px;height:50px;border-radius:25px;corner-shape:bevel;box-shadow:0 0 0 10px black'></div></body>",
        &[
            ((18, 18), WHITE),
            ((28, 28), WHITE),
            ((33, 33), BLACK),
            ((50, 17), BLACK),
        ],
    );
}

#[test]
fn an_inset_shadow_hole_follows_shaped_corners() {
    // The hole is the padding edge moved inwards by the spread along the
    // bevel's normal: its cut lies along x + y = 50 + 10 * sqrt(2).
    corner_shape_pixel(
        "<body style='margin:0'><div style='position:absolute;left:0;top:0;width:100px;height:100px;background:green;border-radius:50px;corner-shape:bevel;box-shadow:inset 0 0 0 10px black'></div></body>",
        &[
            ((20, 20), WHITE),
            ((30, 30), BLACK),
            ((40, 40), GREEN),
            ((50, 5), BLACK),
        ],
    );
}

#[test]
fn a_clip_path_reference_box_follows_shaped_corners() {
    // The content box takes the bevel moved 10px inwards: x + y = 50 + 10 *
    // sqrt(2).
    corner_shape_pixel(
        "<body style='margin:0'><div style='position:absolute;left:0;top:0;box-sizing:border-box;width:100px;height:100px;padding:10px;background:green;border-radius:50px;corner-shape:bevel;clip-path:content-box'></div></body>",
        &[
            ((30, 30), WHITE),
            ((34, 34), GREEN),
            ((50, 12), WHITE),
            ((50, 16), GREEN),
        ],
    );
}

#[test]
fn solid_sides_share_a_shaped_corner_reaching_past_the_widths() {
    // The inner bevel lies along x + y = 20 + 20 * sqrt(2), so the border
    // reaches past the 20px corner box; each side paints its half of it.
    corner_shape_pixel(
        "<body style='margin:0'><div style='position:absolute;left:0;top:0;width:60px;height:60px;border:20px solid black;border-left-color:green;border-radius:20px;corner-shape:bevel'></div></body>",
        &[
            ((24, 21), BLACK),
            ((21, 24), GREEN),
            ((5, 5), WHITE),
            ((30, 30), WHITE),
        ],
    );
}

#[test]
fn a_dashed_border_follows_shaped_corners() {
    corner_shape_pixel(
        "<body style='margin:0'><div style='position:absolute;left:0;top:0;box-sizing:border-box;width:100px;height:100px;border:4px dashed black;border-radius:40px;corner-shape:bevel'></div></body>",
        &[((2, 2), WHITE), ((50, 50), WHITE)],
    );
}
