//! The declarations a page stylesheet gives to the descendants of an inline
//! SVG reach the built-in painter, as they reach the page's vector export.

use anyrender::recording::RenderCommand;
use anyrender::{PaintScene, Scene};
use kurbo::Affine;
use raikiri_html::{
    FontCollectionBuilder, LayoutConfig, LayoutOptions, LayoutStatus, PageDefaults,
    RenderResources, layout, parse_html_with_resources,
};
use raikiri_traits::NodeKind;

fn painted(body: &str) -> Scene {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:50px 50px;margin:0}}body{{margin:0;background:white;font:10px/10px Ahem}}</style>{body}"
    );
    let doc = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(result) = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("layout must complete")
    };
    let page = result.page(0).unwrap();
    let (doc, cascade, page_box, origin) = page.paint_inputs();
    let mut scene = Scene::new();
    raikiri_paint::paint_single_page_with_origin(&mut scene, doc, cascade, page_box, origin)
        .unwrap();
    scene
}

fn raster(body: &str) -> Vec<u8> {
    let scene = painted(body);
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        50,
        50,
    )
}

fn public_svg_raster(body: &str) -> Vec<u8> {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:50px 50px;margin:0}}body{{margin:0;background:white;font:10px/10px Ahem}}</style>{body}"
    );
    let doc = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(result) = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("layout must complete")
    };
    let page = result.page(0).unwrap();
    let (document, cascade, _, _) = page.paint_inputs();
    let svg_node = (0..document.node_count())
        .find(|&node_id| {
            document
                .get_node(node_id)
                .is_some_and(|node| node.kind() == NodeKind::Element && node.is_inline_svg_root())
        })
        .expect("inline SVG root");
    let source = document
        .serialize_svg_subtree(svg_node)
        .unwrap()
        .expect("serialized inline SVG");
    let declarations =
        raikiri_dom::inline_svg_style::inline_svg_element_declarations(document, cascade, svg_node)
            .unwrap();
    let elements: Vec<_> = declarations
        .iter()
        .map(|element| raikiri_svg::SvgElementStyle {
            element_index: element.element_index,
            declarations: &element.declarations,
        })
        .collect();
    let style = cascade.computed.get(svg_node).expect("SVG computed style");
    let family = raikiri_dom::inline_svg_style::svg_font_family(style);
    let color = style.color;
    let svg = raikiri_svg::SvgDocument::parse(source.as_bytes()).unwrap();
    svg.rasterize_at_css_pixel_scale_with_resolved_styles(
        raikiri_svg::SvgViewport {
            width: 50.0,
            height: 50.0,
        },
        raikiri_svg::SvgRootStyle::default(),
        raikiri_svg::SvgResolvedStyles {
            root_color: [color.r, color.g, color.b, color.a],
            font: raikiri_svg::SvgRootFont {
                size: style.font_size.0,
                family: &family,
                weight: style.font_weight,
                style: style.font_style.as_css_str(),
            },
            elements: &elements,
        },
        None,
    )
    .unwrap()
    .rgba
}

fn differences(actual: &[u8], expected: &[u8]) -> usize {
    actual
        .chunks_exact(4)
        .zip(expected.chunks_exact(4))
        .filter(|(actual, expected)| actual != expected)
        .count()
}

/// `body` paints exactly what `reference` does, and that is not a blank page.
#[track_caller]
fn assert_paints_like(body: &str, reference: &str) {
    let expected = raster(reference);
    assert_ne!(differences(&expected, &raster("")), 0, "{reference}");
    let diff = differences(&raster(body), &expected);
    assert_eq!(diff, 0, "{body} differs from {reference}");
}

#[test]
fn a_stylesheet_color_reaches_a_descendant() {
    assert_paints_like(
        "<style>rect{color:blue}</style><svg width=20 height=20><rect width=20 height=20 fill=currentColor /></svg>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_stylesheet_display_none_hides_a_descendant() {
    assert_paints_like(
        "<style>.gone{display:none}</style><svg width=20 height=20><rect class=gone width=10 height=20 fill=red /><rect x=10 width=10 height=20 fill=blue /></svg>",
        "<svg width=20 height=20><rect x=10 width=10 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_stylesheet_opacity_applies_to_a_descendant() {
    assert_paints_like(
        "<style>rect{opacity:.5}</style><svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue opacity=.5 /></svg>",
    );
}

#[test]
fn a_stylesheet_visibility_shows_a_descendant_of_a_hidden_root() {
    let hidden = "<style>svg{visibility:hidden}.shown{visibility:visible}</style>";
    assert_paints_like(
        &format!(
            "{hidden}<svg width=20 height=20><rect width=10 height=20 fill=red /><rect class=shown x=10 width=10 height=20 fill=blue /></svg>"
        ),
        "<svg width=20 height=20><rect x=10 width=10 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_hidden_root_whose_descendants_stay_hidden_paints_nothing() {
    assert_eq!(
        differences(
            &raster(
                "<style>svg{visibility:hidden}p{visibility:visible}</style><svg width=20 height=20><rect width=20 height=20 fill=red /></svg>"
            ),
            &raster("")
        ),
        0
    );
}

#[test]
fn a_stylesheet_fill_beats_the_fill_attribute() {
    assert_paints_like(
        "<style>rect{fill:blue}</style><svg width=20 height=20><rect width=20 height=20 fill=red /></svg>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_stylesheet_fill_on_a_group_is_inherited_by_its_shapes() {
    assert_paints_like(
        "<style>g{fill:blue}</style><svg width=20 height=20><g><rect width=20 height=20 /></g></svg>",
        "<svg width=20 height=20><g fill=blue><rect width=20 height=20 /></g></svg>",
    );
}

#[test]
fn a_stylesheet_fill_none_removes_the_fill() {
    assert_paints_like(
        "<style>.bare{fill:none}</style><svg width=20 height=20><rect class=bare width=10 height=20 fill=red /><rect x=10 width=10 height=20 fill=blue /></svg>",
        "<svg width=20 height=20><rect x=10 width=10 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_stylesheet_fill_may_reference_a_gradient() {
    let defs = "<defs><linearGradient id=g><stop offset=0 stop-color=blue /><stop offset=1 stop-color=lime /></linearGradient></defs>";
    assert_paints_like(
        &format!(
            "<style>rect{{fill:url(#g)}}</style><svg width=20 height=20>{defs}<rect width=20 height=20 fill=red /></svg>"
        ),
        &format!("<svg width=20 height=20>{defs}<rect width=20 height=20 fill='url(#g)' /></svg>"),
    );
}

#[test]
fn a_stylesheet_stroke_and_stroke_width_draw_an_outline() {
    assert_paints_like(
        "<style>rect{stroke:blue;stroke-width:4px}</style><svg width=30 height=30><rect x=5 y=5 width=20 height=20 fill=none /></svg>",
        "<svg width=30 height=30><rect x=5 y=5 width=20 height=20 fill=none stroke=blue stroke-width=4 /></svg>",
    );
}

#[test]
fn a_stylesheet_stroke_width_in_ems_follows_the_svg_font_size() {
    assert_paints_like(
        "<style>rect{stroke:blue;stroke-width:.5em}</style><svg width=30 height=30><rect x=5 y=5 width=20 height=20 fill=none /></svg>",
        "<svg width=30 height=30><rect x=5 y=5 width=20 height=20 fill=none stroke=blue stroke-width=5 /></svg>",
    );
}

#[test]
fn inherited_relative_presentation_stroke_uses_the_declaring_font_size() {
    assert_paints_like(
        "<svg width=50 height=50><g style='font-size:20px' stroke='black' stroke-width='2em'><path d='M25 0V50' style='font-size:10px;stroke-width:inherit' /></g></svg>",
        "<svg width=50 height=50><path d='M25 0V50' stroke='black' stroke-width='40' /></svg>",
    );
}

#[test]
fn public_svg_rasterizer_uses_the_declaring_font_size_for_inherited_presentation_stroke() {
    let actual = public_svg_raster(
        "<svg width=50 height=50><g style='font-size:20px' stroke='black' stroke-width='2em'><path d='M25 0V50' style='font-size:10px;stroke-width:inherit' /></g></svg>",
    );
    let expected = public_svg_raster(
        "<svg width=50 height=50><path d='M25 0V50' stroke='black' stroke-width='40' /></svg>",
    );
    assert_eq!(differences(&actual, &expected), 0);
}

#[test]
fn an_svg_stylesheet_stroke_width_still_beats_a_relative_presentation_attribute() {
    assert_paints_like(
        "<svg width=50 height=50><style>g{stroke-width:5px}</style><g style='font-size:20px' stroke='black' stroke-width='2em'><path d='M25 0V50' style='font-size:10px;stroke-width:inherit' /></g></svg>",
        "<svg width=50 height=50><path d='M25 0V50' stroke='black' stroke-width='5' /></svg>",
    );
}

#[test]
fn stylesheet_fill_and_stroke_opacities_apply_separately() {
    assert_paints_like(
        "<style>rect{fill-opacity:.25;stroke-opacity:50%}</style><svg width=30 height=30><rect x=5 y=5 width=20 height=20 fill=blue stroke=red stroke-width=4 /></svg>",
        "<svg width=30 height=30><rect x=5 y=5 width=20 height=20 fill=blue stroke=red stroke-width=4 fill-opacity=.25 stroke-opacity=.5 /></svg>",
    );
}

#[test]
fn an_important_stylesheet_fill_beats_the_style_attribute() {
    assert_paints_like(
        "<style>rect{fill:blue !important}</style><svg width=20 height=20><rect width=20 height=20 style='fill:red' /></svg>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_style_attribute_fill_beats_the_stylesheet() {
    assert_paints_like(
        "<style>rect{fill:red}</style><svg width=20 height=20><rect width=20 height=20 style='fill:blue' /></svg>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_style_element_inside_the_svg_sets_a_fill() {
    assert_paints_like(
        "<svg width=20 height=20><style>rect{fill:blue}</style><rect width=20 height=20 fill=red /></svg>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn the_later_of_a_page_rule_and_an_svg_style_rule_wins_a_fill() {
    assert_paints_like(
        "<style>rect{fill:red}</style><svg width=20 height=20><style>rect{fill:blue}</style><rect width=20 height=20 /></svg>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
    assert_paints_like(
        "<svg width=20 height=20><style>rect{fill:red}</style><rect width=20 height=20 /></svg><style>rect{fill:blue}</style>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_stylesheet_fill_on_the_root_reaches_the_descendants_that_set_none() {
    assert_paints_like(
        "<style>svg{fill:blue}</style><svg width=20 height=20><rect width=10 height=20 /><rect x=10 width=10 height=20 fill=red /></svg>",
        "<svg width=20 height=20><rect width=10 height=20 fill=blue /><rect x=10 width=10 height=20 fill=red /></svg>",
    );
}

#[test]
fn a_stylesheet_fill_on_the_root_beats_the_fill_attribute_of_the_root() {
    assert_paints_like(
        "<style>svg{fill:blue}</style><svg width=20 height=20 fill=red><rect width=20 height=20 /></svg>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_stylesheet_current_color_fill_on_the_root_paints_an_icon_in_its_color() {
    assert_paints_like(
        "<style>svg{fill:currentColor;color:blue}</style><svg width=20 height=20><path d='M0 0h20v20H0z' /></svg>",
        "<svg width=20 height=20><path d='M0 0h20v20H0z' fill=blue /></svg>",
    );
}

#[test]
fn a_stylesheet_stroke_on_the_root_reaches_the_descendants() {
    assert_paints_like(
        "<style>svg{stroke:blue;stroke-width:4px}</style><svg width=20 height=20><rect x=4 y=4 width=12 height=12 fill=none /></svg>",
        "<svg width=20 height=20><rect x=4 y=4 width=12 height=12 fill=none stroke=blue stroke-width=4 /></svg>",
    );
}

#[test]
fn revert_layer_on_a_fill_rolls_back_to_the_fill_attribute() {
    assert_paints_like(
        "<style>@layer a, b; @layer b {rect{fill:revert-layer}}</style><svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn an_overridden_fill_attribute_still_matches_the_svgs_attribute_selectors() {
    // `paint-order` is not a property the page cascade carries, so only the
    // SVG's own stylesheet can apply it, and only while the rule's
    // `[fill=red]` still matches the element whose `fill` the page overrides.
    assert_paints_like(
        "<style>rect{fill:blue;stroke:green;stroke-width:4px}</style><svg width=20 height=20><style>rect[fill=red]{paint-order:stroke}</style><rect x=4 y=4 width=12 height=12 fill=red /></svg>",
        "<svg width=20 height=20><rect x=4 y=4 width=12 height=12 fill=blue stroke=green stroke-width=4 paint-order=stroke /></svg>",
    );
}

#[test]
fn a_stylesheet_dasharray_dashes_the_stroke() {
    assert_paints_like(
        "<style>path{stroke:black;stroke-width:4px;stroke-dasharray:4px 4px}</style><svg width=20 height=20><path d='M0 10h20' fill=none /></svg>",
        "<svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 stroke-dasharray='4 4' /></svg>",
    );
}

#[test]
fn a_stylesheet_dasharray_beats_the_attribute_and_none_removes_it() {
    assert_paints_like(
        "<style>path{stroke-dasharray:2 6}</style><svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 stroke-dasharray='8 8' /></svg>",
        "<svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 stroke-dasharray='2 6' /></svg>",
    );
    assert_paints_like(
        "<style>path{stroke-dasharray:none}</style><svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 stroke-dasharray='8 8' /></svg>",
        "<svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 /></svg>",
    );
}

#[test]
fn a_stylesheet_dashoffset_shifts_the_dashes() {
    assert_paints_like(
        "<style>path{stroke:black;stroke-width:4px;stroke-dasharray:6 6;stroke-dashoffset:3px}</style><svg width=20 height=20><path d='M0 10h20' fill=none /></svg>",
        "<svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 stroke-dasharray='6 6' stroke-dashoffset='3' /></svg>",
    );
}

#[test]
fn an_invalid_stylesheet_dasharray_keeps_the_earlier_declaration() {
    assert_paints_like(
        "<style>path{stroke:black;stroke-width:4px;stroke-dasharray:4 4;stroke-dasharray:4 -4}</style><svg width=20 height=20><path d='M0 10h20' fill=none /></svg>",
        "<svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 stroke-dasharray='4 4' /></svg>",
    );
}

#[test]
fn a_stylesheet_dasharray_on_the_root_reaches_the_descendants() {
    assert_paints_like(
        "<style>svg{stroke:black;stroke-width:4px;stroke-dasharray:4 4}</style><svg width=20 height=20><path d='M0 10h20' fill=none /><path d='M0 4h20' fill=none stroke-dasharray=none /></svg>",
        "<svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 stroke-dasharray='4 4' /><path d='M0 4h20' fill=none stroke=black stroke-width=4 stroke-dasharray=none /></svg>",
    );
}

#[test]
fn a_stylesheet_fill_rule_opens_a_hole() {
    assert_paints_like(
        "<style>path{fill:blue;fill-rule:evenodd}</style><svg width=20 height=20><path d='M2 2h16v16h-16z M6 6h8v8h-8z' /></svg>",
        "<svg width=20 height=20><path d='M2 2h16v16h-16z M6 6h8v8h-8z' fill=blue fill-rule=evenodd /></svg>",
    );
}

#[test]
fn a_stylesheet_fill_rule_on_a_group_is_inherited_by_its_shapes() {
    assert_paints_like(
        "<style>g{fill-rule:evenodd}</style><svg width=20 height=20><g><path d='M2 2h16v16h-16z M6 6h8v8h-8z' fill=blue /></g></svg>",
        "<svg width=20 height=20><g><path d='M2 2h16v16h-16z M6 6h8v8h-8z' fill=blue fill-rule=evenodd /></g></svg>",
    );
}

#[test]
fn a_stylesheet_clip_rule_clips_with_a_hole() {
    assert_paints_like(
        "<style>.k{clip-rule:evenodd}</style><svg width=20 height=20><clipPath id=c><path class=k d='M2 2h16v16h-16z M6 6h8v8h-8z' /></clipPath><rect width=20 height=20 fill=blue clip-path='url(#c)' /></svg>",
        "<svg width=20 height=20><clipPath id=c><path clip-rule=evenodd d='M2 2h16v16h-16z M6 6h8v8h-8z' /></clipPath><rect width=20 height=20 fill=blue clip-path='url(#c)' /></svg>",
    );
}

#[test]
fn a_stylesheet_linecap_rounds_the_ends() {
    assert_paints_like(
        "<style>line{stroke:black;stroke-width:8px;stroke-linecap:round}</style><svg width=20 height=20><line x1=6 y1=10 x2=14 y2=10 /></svg>",
        "<svg width=20 height=20><line x1=6 y1=10 x2=14 y2=10 stroke=black stroke-width=8 stroke-linecap=round /></svg>",
    );
}

#[test]
fn a_stylesheet_linejoin_bevels_the_corner() {
    assert_paints_like(
        "<style>polyline{fill:none;stroke:black;stroke-width:4px;stroke-linejoin:bevel}</style><svg width=20 height=20><polyline points='4,16 10,4 16,16' /></svg>",
        "<svg width=20 height=20><polyline points='4,16 10,4 16,16' fill=none stroke=black stroke-width=4 stroke-linejoin=bevel /></svg>",
    );
}

#[test]
fn a_stylesheet_miterlimit_bevels_a_long_miter() {
    assert_paints_like(
        "<style>polyline{fill:none;stroke:black;stroke-width:4px;stroke-miterlimit:1}</style><svg width=20 height=20><polyline points='4,16 10,4 16,16' /></svg>",
        "<svg width=20 height=20><polyline points='4,16 10,4 16,16' fill=none stroke=black stroke-width=4 stroke-miterlimit=1 /></svg>",
    );
}

#[test]
fn revert_layer_on_a_dasharray_rolls_back_to_the_earlier_layer() {
    assert_paints_like(
        "<style>@layer a, b; @layer a {path{stroke-dasharray:2 6}} @layer b {path{stroke-dasharray:revert-layer}}</style><svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 stroke-dasharray='8 8' /></svg>",
        "<svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 stroke-dasharray='2 6' /></svg>",
    );
}

#[test]
fn a_fill_attribute_may_name_a_variable_of_the_page() {
    assert_paints_like(
        "<div style='--paint:blue'><svg width=20 height=20><rect width=20 height=20 fill='var(--paint)' /></svg></div>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_fill_attribute_may_name_a_variable_of_the_svg() {
    assert_paints_like(
        "<svg width=20 height=20 style='--paint:blue'><rect width=20 height=20 fill='var(--paint)' /></svg>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_stroke_attribute_variable_falls_back_when_nothing_defines_it() {
    assert_paints_like(
        "<svg width=20 height=20><rect x=4 y=4 width=12 height=12 fill=none stroke='var(--missing, blue)' stroke-width=4 /></svg>",
        "<svg width=20 height=20><rect x=4 y=4 width=12 height=12 fill=none stroke=blue stroke-width=4 /></svg>",
    );
}

#[test]
fn a_dasharray_attribute_may_name_a_variable() {
    assert_paints_like(
        "<div style='--dash:4 4'><svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 stroke-dasharray='var(--dash)' /></svg></div>",
        "<svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 stroke-dasharray='4 4' /></svg>",
    );
}

#[test]
fn a_fill_attribute_variable_that_nothing_defines_inherits_the_parents_fill() {
    assert_paints_like(
        "<svg width=20 height=20><g fill=blue><rect width=20 height=20 fill='var(--missing)' /></g></svg>",
        "<svg width=20 height=20><g fill=blue><rect width=20 height=20 /></g></svg>",
    );
}

#[test]
fn an_inherited_dasharray_keeps_the_font_relative_lengths_of_the_parent() {
    assert_paints_like(
        "<style>g{font-size:20px;stroke:black;stroke-width:4px;stroke-dasharray:1em 1em}path{font-size:10px;stroke-dasharray:inherit}</style><svg width=50 height=20><g><path d='M0 10h50' fill=none /></g></svg>",
        "<svg width=50 height=20><path d='M0 10h50' fill=none stroke=black stroke-width=4 stroke-dasharray='20 20' /></svg>",
    );
}

#[test]
fn an_inherited_stroke_width_keeps_the_font_relative_length_of_the_parent() {
    assert_paints_like(
        "<style>g{font-size:20px;stroke:black;stroke-width:.25em}path{font-size:10px;stroke-width:inherit}</style><svg width=50 height=20><g><path d='M0 10h50' fill=none /></g></svg>",
        "<svg width=50 height=20><path d='M0 10h50' fill=none stroke=black stroke-width=5 /></svg>",
    );
}

#[test]
fn a_used_definition_resolves_a_font_relative_stroke_width_for_each_instance() {
    assert_paints_like(
        "<style>path{stroke:black;stroke-width:.25em}use{font-size:20px}</style><svg width=50 height=20><defs><path id=p d='M0 10h50' fill=none /></defs><use href='#p' /></svg>",
        "<svg width=50 height=20><path d='M0 10h50' fill=none stroke=black stroke-width=5 /></svg>",
    );
}

#[test]
fn an_inherited_stroke_width_in_a_used_definition_comes_from_the_use_element() {
    assert_paints_like(
        "<style>use{stroke:black;stroke-width:2em;font-size:20px}path{font-size:10px;stroke-width:inherit}</style><svg width=50 height=50><defs><path id=p d='M25 0V50' /></defs><use href='#p' /></svg>",
        "<svg width=50 height=50><path d='M25 0V50' stroke=black stroke-width=40 /></svg>",
    );
}

#[test]
fn an_inherited_stroke_width_in_a_used_definition_skips_the_ancestors_of_the_definition() {
    assert_paints_like(
        "<style>defs{font-size:5px;stroke-width:3em}use{stroke:black;stroke-width:2em;font-size:20px}path{font-size:10px;stroke-width:inherit}</style><svg width=50 height=50><defs><path id=p d='M25 0V50' /></defs><use href='#p' /></svg>",
        "<svg width=50 height=50><path d='M25 0V50' stroke=black stroke-width=40 /></svg>",
    );
}

#[test]
fn an_inherited_stroke_width_in_a_used_definition_comes_from_the_group_around_the_use() {
    assert_paints_like(
        "<style>g{stroke:black;stroke-width:2em;font-size:20px}path{font-size:10px;stroke-width:inherit}</style><svg width=50 height=50><defs><path id=p d='M25 0V50' /></defs><g><use href='#p' /></g></svg>",
        "<svg width=50 height=50><path d='M25 0V50' stroke=black stroke-width=40 /></svg>",
    );
}

#[test]
fn each_use_instance_inherits_the_stroke_width_of_its_own_use_element() {
    assert_paints_like(
        "<style>path{stroke:black;font-size:10px;stroke-width:inherit}#a{stroke-width:1em;font-size:10px}#b{stroke-width:1em;font-size:20px}</style><svg width=50 height=50><defs><path id=p d='M0 10h50' /></defs><use href='#p' id='a' /><use href='#p' id='b' y='20' /></svg>",
        "<svg width=50 height=50><path d='M0 10h50' stroke=black stroke-width=10 /><path d='M0 30h50' stroke=black stroke-width=20 /></svg>",
    );
}

#[test]
fn an_inherited_dasharray_in_a_used_definition_comes_from_the_use_element() {
    assert_paints_like(
        "<style>use{stroke:black;stroke-width:4px;stroke-dasharray:1em 3em;font-size:5px}path{font-size:10px;stroke-dasharray:inherit}</style><svg width=50 height=50><defs><path id=p d='M0 25h50' /></defs><use href='#p' /></svg>",
        "<svg width=50 height=50><path d='M0 25h50' stroke=black stroke-width=4 stroke-dasharray='5 15' /></svg>",
    );
}

#[test]
fn a_presentation_attribute_of_the_use_element_gives_an_inheriting_definition_its_stroke_width() {
    assert_paints_like(
        "<style>path{font-size:10px;stroke-width:inherit}</style><svg width=50 height=50><defs><path id=p d='M25 0V50' /></defs><use href='#p' stroke='black' stroke-width='2em' style='font-size:20px' /></svg>",
        "<svg width=50 height=50><path d='M25 0V50' stroke=black stroke-width=40 /></svg>",
    );
}

#[test]
fn a_use_element_written_with_xlink_href_gives_an_inheriting_definition_its_stroke_width() {
    assert_paints_like(
        "<style>defs{font-size:5px;stroke-width:3em}use{stroke:black;stroke-width:2em;font-size:20px}path{font-size:10px;stroke-width:inherit}</style><svg width=50 height=50><defs><path id=p d='M25 0V50' /></defs><use xlink:href='#p' /></svg>",
        "<svg width=50 height=50><path d='M25 0V50' stroke=black stroke-width=40 /></svg>",
    );
}

#[test]
fn an_element_drawn_in_place_and_by_a_use_inherits_in_each_place() {
    assert_paints_like(
        "<style>path{stroke:black;font-size:10px;stroke-width:inherit}.a{stroke-width:.5em;font-size:20px}.b{stroke-width:.5em;font-size:40px}</style><svg width=50 height=50><g class=a><path id=p d='M0 10h50' /></g><g class=b><use href='#p' y='20' /></g></svg>",
        "<svg width=50 height=50><path d='M0 10h50' stroke=black stroke-width=10 /><path d='M0 30h50' stroke=black stroke-width=20 /></svg>",
    );
}

#[test]
fn an_inherited_stroke_width_comes_from_a_group_nested_deeper_in_the_used_definition() {
    assert_paints_like(
        "<style>.x{stroke:black;stroke-width:2em;font-size:20px}path{font-size:10px;stroke-width:inherit}</style><svg width=50 height=50><defs><g id=d><g class=x><path d='M25 0V50' /></g></g></defs><use href='#d' /></svg>",
        "<svg width=50 height=50><path d='M25 0V50' stroke=black stroke-width=40 /></svg>",
    );
}

#[test]
fn an_inherited_stroke_width_inside_a_used_definition_comes_from_the_group_in_the_definition() {
    assert_paints_like(
        "<style>g{stroke:black;stroke-width:2em;font-size:20px}path{font-size:10px;stroke-width:inherit}</style><svg width=50 height=50><defs><g id=d><path d='M25 0V50' /></g></defs><use href='#d' /></svg>",
        "<svg width=50 height=50><path d='M25 0V50' stroke=black stroke-width=40 /></svg>",
    );
}

#[test]
fn a_nested_use_target_inherits_from_the_use_element_that_instantiates_it() {
    // The path is a target of its own and part of the group another `use`
    // element instantiates: the first copy takes the width of the group around
    // its `use`, the second one that of the group in the definition.
    assert_paints_like(
        "<style>.a{stroke:black;font-size:20px;stroke-width:2em}.p{font-size:10px;stroke-width:inherit}</style><svg width=100 height=50><defs><g id=o><g class=a><path id=i class=p d='M0 0V50' /></g></g></defs><g stroke=black stroke-width=2><use href='#i' x=10 /></g><use href='#o' x=70 /></svg>",
        "<svg width=100 height=50><path d='M10 0V50' stroke=black stroke-width=2 /><path d='M70 0V50' stroke=black stroke-width=40 /></svg>",
    );
}

#[test]
fn an_inherited_stroke_width_comes_from_the_nearest_ancestor_that_sets_it_by_attribute() {
    assert_paints_like(
        "<style>svg{font-size:30px;stroke:black;stroke-width:1em}g{font-size:4px}path{font-size:10px;stroke-width:inherit}</style><svg width=50 height=20><g stroke-width='2em'><path d='M0 10h50' fill=none /></g></svg>",
        "<svg width=50 height=20><path d='M0 10h50' fill=none stroke=black stroke-width=8 /></svg>",
    );
}

#[test]
fn an_html_ancestors_fill_reaches_the_svg() {
    assert_paints_like(
        "<div style='fill:blue'><svg width=20 height=20><rect width=20 height=20 /></svg></div>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn an_html_ancestors_dasharray_dashes_the_svg_stroke() {
    assert_paints_like(
        "<style>body{stroke-dasharray:4 4}</style><svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 /></svg>",
        "<svg width=20 height=20><path d='M0 10h20' fill=none stroke=black stroke-width=4 stroke-dasharray='4 4' /></svg>",
    );
}

#[test]
fn an_html_ancestors_paint_yields_to_the_svgs_own_attribute() {
    assert_paints_like(
        "<div style='fill:red'><svg width=20 height=20><rect width=20 height=20 fill=blue /></svg></div>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_root_that_inherits_its_fill_takes_the_html_ancestors() {
    assert_paints_like(
        "<style>div{fill:blue}svg{fill:inherit}</style><div><svg width=20 height=20><rect width=20 height=20 /></svg></div>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn an_html_ancestors_font_relative_stroke_width_is_resolved_where_it_is_declared() {
    assert_paints_like(
        "<div style='font-size:20px;stroke:black;stroke-width:.25em'><svg width=50 height=20 style='font-size:10px'><path d='M0 10h50' fill=none /></svg></div>",
        "<svg width=50 height=20><path d='M0 10h50' fill=none stroke=black stroke-width=5 /></svg>",
    );
}

#[test]
fn an_html_ancestors_paint_yields_to_the_roots_own_attribute() {
    assert_paints_like(
        "<div style='fill:red'><svg width=20 height=20 fill=blue><rect width=20 height=20 /></svg></div>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_roots_inherit_beats_its_own_attribute_and_takes_the_html_ancestors_paint() {
    assert_paints_like(
        "<div style='fill:red'><svg width=20 height=20 fill=blue style='fill:inherit'><rect width=20 height=20 /></svg></div>",
        "<svg width=20 height=20><rect width=20 height=20 fill=red /></svg>",
    );
}

#[test]
fn a_roots_current_color_fill_is_not_replaced_by_an_html_ancestors_fill() {
    assert_paints_like(
        "<div style='fill:red'><svg width=20 height=20 style='fill:currentColor;color:blue'><rect width=20 height=20 /></svg></div>",
        "<svg width=20 height=20><rect width=20 height=20 fill=blue /></svg>",
    );
}

#[test]
fn a_stylesheet_size_gives_a_rect_its_width_and_height() {
    assert_paints_like(
        "<style>rect{width:20px;height:20px}</style><svg width=30 height=30><rect/></svg>",
        "<svg width=30 height=30><rect width=20 height=20 /></svg>",
    );
    assert_paints_like(
        "<style>rect{width:20px;height:20px}</style><svg width=30 height=30><rect width=5 height=5 /></svg>",
        "<svg width=30 height=30><rect width=20 height=20 /></svg>",
    );
}

#[test]
fn a_stylesheet_position_moves_a_rect_and_a_use() {
    assert_paints_like(
        "<style>rect{x:10px;y:5px}</style><svg width=30 height=30><rect width=10 height=10 /></svg>",
        "<svg width=30 height=30><rect x=10 y=5 width=10 height=10 /></svg>",
    );
    assert_paints_like(
        "<style>use{x:15px;y:5px}</style><svg width=30 height=30><defs><rect id=r width=10 height=10 /></defs><use href='#r' /></svg>",
        "<svg width=30 height=30><defs><rect id=r width=10 height=10 /></defs><use href='#r' x=15 y=5 /></svg>",
    );
}

#[test]
fn a_stylesheet_gives_a_circle_and_an_ellipse_their_center_and_radii() {
    assert_paints_like(
        "<style>circle{cx:15px;cy:15px;r:10px}</style><svg width=30 height=30><circle /></svg>",
        "<svg width=30 height=30><circle cx=15 cy=15 r=10 /></svg>",
    );
    assert_paints_like(
        "<style>ellipse{cx:15px;cy:15px;rx:12px;ry:8px}</style><svg width=30 height=30><ellipse /></svg>",
        "<svg width=30 height=30><ellipse cx=15 cy=15 rx=12 ry=8 /></svg>",
    );
}

#[test]
fn a_stylesheet_rounds_the_corners_of_a_rect() {
    assert_paints_like(
        "<style>rect{rx:8px;ry:8px}</style><svg width=30 height=30><rect width=30 height=30 /></svg>",
        "<svg width=30 height=30><rect width=30 height=30 rx=8 ry=8 /></svg>",
    );
    assert_paints_like(
        "<style>rect{rx:auto;ry:6px}</style><svg width=30 height=30><rect width=30 height=30 rx=1 /></svg>",
        "<svg width=30 height=30><rect width=30 height=30 ry=6 /></svg>",
    );
}

#[test]
fn a_stylesheet_path_replaces_the_data_of_a_path() {
    assert_paints_like(
        "<style>path{d:path(\"M5 5h20v20h-20z\")}</style><svg width=30 height=30><path /></svg>",
        "<svg width=30 height=30><path d='M5 5h20v20h-20z' /></svg>",
    );
    assert_paints_like(
        "<style>.n{d:none}</style><svg width=30 height=30><path class=n d='M0 0h30v30h-30z' fill=red /><rect x=10 width=10 height=30 fill=blue /></svg>",
        "<svg width=30 height=30><rect x=10 width=10 height=30 fill=blue /></svg>",
    );
}

#[test]
fn a_stylesheet_geometry_in_percentages_and_ems_follows_the_svg() {
    assert_paints_like(
        "<style>rect{width:50%;height:50%;x:25%}</style><svg width=40 height=40><rect/></svg>",
        "<svg width=40 height=40><rect x=10 width=20 height=20 /></svg>",
    );
    assert_paints_like(
        "<style>rect{width:2em;height:1em}</style><svg width=30 height=30 style='font-size:10px'><rect/></svg>",
        "<svg width=30 height=30><rect width=20 height=10 /></svg>",
    );
}

#[test]
fn stylesheet_geometry_follows_the_cascade() {
    assert_paints_like(
        "<style>rect{width:10px}.a{width:20px}</style><svg width=30 height=30><rect class=a width=40 height=10 /></svg>",
        "<svg width=30 height=30><rect width=20 height=10 /></svg>",
    );
    assert_paints_like(
        "<style>rect{width:10px}</style><svg width=30 height=30><rect style='width:20px' height=10 /></svg>",
        "<svg width=30 height=30><rect width=20 height=10 /></svg>",
    );
    assert_paints_like(
        "<style>rect{width:10px !important}</style><svg width=30 height=30><rect style='width:20px' height=10 /></svg>",
        "<svg width=30 height=30><rect width=10 height=10 /></svg>",
    );
    assert_paints_like(
        "<style>.card rect{width:20px;height:20px}</style><div class=card><svg width=30 height=30><rect /></svg></div>",
        "<svg width=30 height=30><rect width=20 height=20 /></svg>",
    );
}

#[test]
fn the_later_of_a_page_rule_and_an_svg_style_rule_wins_a_width() {
    assert_paints_like(
        "<style>rect{width:10px}</style><svg width=30 height=30><style>rect{width:20px}</style><rect height=10 /></svg>",
        "<svg width=30 height=30><rect width=20 height=10 /></svg>",
    );
    assert_paints_like(
        "<svg width=30 height=30><style>rect{width:10px}</style><rect height=10 /></svg><style>rect{width:20px}</style>",
        "<svg width=30 height=30><rect width=20 height=10 /></svg>",
    );
}

#[test]
fn a_stylesheet_geometry_that_resets_a_size_leaves_nothing_to_draw() {
    for rule in [".i{width:initial}", ".i{width:0}", ".i{all:unset}"] {
        assert_paints_like(
            &format!(
                "<style>{rule}</style><svg width=30 height=30><rect class=i width=30 height=30 fill=red /><circle cx=20 cy=20 r=5 fill=blue /></svg>"
            ),
            "<svg width=30 height=30><circle cx=20 cy=20 r=5 fill=blue /></svg>",
        );
    }
}

#[test]
fn a_stylesheet_geometry_that_does_not_apply_to_an_element_changes_nothing() {
    assert_paints_like(
        "<style>circle{width:40px;height:40px;x:20px;rx:9px}g{r:20px}svg svg{width:10px}</style><svg width=30 height=30><g><circle cx=10 cy=10 r=5 /></g><svg width=20 height=20><rect width=20 height=20 /></svg></svg>",
        "<svg width=30 height=30><g><circle cx=10 cy=10 r=5 /></g><svg width=20 height=20><rect width=20 height=20 /></svg></svg>",
    );
}

#[test]
fn an_invalid_stylesheet_geometry_declaration_leaves_the_attribute_alone() {
    assert_paints_like(
        "<style>rect{width:bogus;height:-5px}</style><svg width=30 height=30><rect width=20 height=10 /></svg>",
        "<svg width=30 height=30><rect width=20 height=10 /></svg>",
    );
    assert_paints_like(
        "<style>circle{r:-5px}</style><svg width=30 height=30><circle cx=15 cy=15 r=10 /></svg>",
        "<svg width=30 height=30><circle cx=15 cy=15 r=10 /></svg>",
    );
    assert_paints_like(
        "<style>rect{width:20px;width:bogus}</style><svg width=30 height=30><rect height=10 /></svg>",
        "<svg width=30 height=30><rect width=20 height=10 /></svg>",
    );
}

#[test]
fn a_shape_size_that_inherits_takes_the_computed_size_of_its_parent() {
    // The size of the `svg` element, written as attributes.
    assert_paints_like(
        "<style>rect{width:inherit;height:inherit}</style><svg width=30 height=30><rect width=5 height=5 fill=blue /></svg>",
        "<svg width=30 height=30><rect width=30 height=30 fill=blue /></svg>",
    );
    // A group that a rule gives a width.
    assert_paints_like(
        "<style>g{width:12px}rect{width:inherit}</style><svg width=30 height=30><g><rect width=5 height=10 fill=blue /></g></svg>",
        "<svg width=30 height=30><g><rect width=12 height=10 fill=blue /></g></svg>",
    );
    // A group has no size, which is `auto`, and a rect of that width is not
    // drawn.
    assert_paints_like(
        "<style>rect{width:inherit}</style><svg width=30 height=30><g><rect width=5 height=5 fill=red /></g><circle cx=20 cy=20 r=5 fill=blue /></svg>",
        "<svg width=30 height=30><circle cx=20 cy=20 r=5 fill=blue /></svg>",
    );
}

#[test]
fn a_geometry_that_inherits_takes_the_value_of_its_parent() {
    // A rule that gives the parent a value, in one or in two levels.
    assert_paints_like(
        "<style>g{x:7px}rect{x:inherit}</style><svg width=30 height=30><g><rect x=1 width=10 height=10 fill=blue /></g></svg>",
        "<svg width=30 height=30><g><rect x=7 width=10 height=10 fill=blue /></g></svg>",
    );
    assert_paints_like(
        "<style>g{x:7px}g g,rect{x:inherit}</style><svg width=30 height=30><g><g><rect x=1 width=10 height=10 fill=blue /></g></g></svg>",
        "<svg width=30 height=30><g><g><rect x=7 width=10 height=10 fill=blue /></g></g></svg>",
    );
    assert_paints_like(
        "<style>g{r:8px}circle{r:inherit}</style><svg width=30 height=30><g><circle cx=15 cy=15 r=3 fill=blue /></g></svg>",
        "<svg width=30 height=30><g><circle cx=15 cy=15 r=8 fill=blue /></g></svg>",
    );
    // The `svg` element, by a rule or by its attributes.
    assert_paints_like(
        "<style>svg{x:4px}rect{x:inherit}</style><svg width=30 height=30><rect x=1 width=10 height=10 fill=blue /></svg>",
        "<svg width=30 height=30><rect x=4 width=10 height=10 fill=blue /></svg>",
    );
    assert_paints_like(
        "<style>rect{x:inherit}</style><svg width=30 height=30><svg x=5 width=25 height=25><rect x=1 width=10 height=10 fill=blue /></svg></svg>",
        "<svg width=30 height=30><svg x=5 width=25 height=25><rect x=5 width=10 height=10 fill=blue /></svg></svg>",
    );
    assert_paints_like(
        "<style>rect{x:inherit}</style><svg width=30 height=30><svg x=2mm width=25 height=25><rect x=1 width=10 height=10 fill=blue /></svg></svg>",
        "<svg width=30 height=30><svg x=2mm width=25 height=25><rect x=2mm width=10 height=10 fill=blue /></svg></svg>",
    );
    // A parent that has nothing gives the initial value.
    assert_paints_like(
        "<style>rect{x:inherit}</style><svg width=30 height=30><g><rect x=9 width=10 height=10 fill=blue /></g></svg>",
        "<svg width=30 height=30><g><rect x=0 width=10 height=10 fill=blue /></g></svg>",
    );
}

#[test]
fn a_path_whose_data_has_an_error_does_not_take_part_in_the_cascade() {
    assert_paints_like(
        "<style>path{d:path('M0 0h20v20h-20z');d:path('not a path')}</style><svg width=30 height=30><path fill=blue /></svg>",
        "<svg width=30 height=30><path d='M0 0h20v20h-20z' fill=blue /></svg>",
    );
}

#[test]
fn a_geometry_that_inherits_in_an_instantiated_shape_is_left_to_its_attribute() {
    // Each `use` element is another parent of the shape it instantiates, and
    // the declarations of the shape serve every instance.
    let drawn = "<svg width=30 height=30><defs><rect id=t x=4 width=10 height=10 fill=blue /></defs><use href='#t' /></svg>";
    assert_paints_like(
        "<style>rect{x:inherit}</style><svg width=30 height=30><defs><rect id=t x=4 width=10 height=10 fill=blue /></defs><use href='#t' /></svg>",
        drawn,
    );
}

#[test]
fn a_geometry_that_inherits_a_font_relative_length_keeps_the_font_size_of_the_parent() {
    // The inherited value is the computed length of the parent, not the text
    // read again at the font size of the shape.
    assert_paints_like(
        "<style>g{x:1em;font-size:20px}rect{x:inherit;font-size:10px}</style><svg width=40 height=30><g><rect x=1 width=10 height=10 fill=blue /></g></svg>",
        "<svg width=40 height=30><g><rect x=20 width=10 height=10 fill=blue /></g></svg>",
    );
    assert_paints_like(
        "<style>g{x:1em;font-size:20px}g g{x:inherit;font-size:5px}rect{x:inherit;font-size:10px}</style><svg width=40 height=30><g><g><rect x=1 width=10 height=10 fill=blue /></g></g></svg>",
        "<svg width=40 height=30><g><g><rect x=20 width=10 height=10 fill=blue /></g></g></svg>",
    );
    assert_paints_like(
        "<style>rect{x:inherit;font-size:10px}</style><svg width=60 height=30><svg x=1em y=0 width=30 height=25 style='font-size:20px'><rect x=1 width=10 height=10 fill=blue /></svg></svg>",
        "<svg width=60 height=30><svg x=20 y=0 width=30 height=25 style='font-size:20px'><rect x=20 width=10 height=10 fill=blue /></svg></svg>",
    );
}

#[test]
fn a_size_in_the_style_attribute_is_read_by_the_svg_renderer_not_the_cascade() {
    // A number without a unit is a length in the `style` attribute of an SVG
    // element, so the last declaration is the one that counts.
    assert_paints_like(
        "<svg width=40 height=30><rect height=10 style='width:10px;width:20' fill=blue /></svg>",
        "<svg width=40 height=30><rect height=10 width=20 fill=blue /></svg>",
    );
    // The attribute beats a rule that is not important, and an important rule
    // beats the attribute.
    assert_paints_like(
        "<style>rect{width:30px}</style><svg width=40 height=30><rect height=10 style='width:10px;width:20' fill=blue /></svg>",
        "<svg width=40 height=30><rect height=10 width=20 fill=blue /></svg>",
    );
    assert_paints_like(
        "<style>rect{width:30px !important}</style><svg width=40 height=30><rect height=10 style='width:10px;width:20' fill=blue /></svg>",
        "<svg width=40 height=30><rect height=10 width=30 fill=blue /></svg>",
    );
}

#[test]
fn unitless_inline_svg_sizes_beat_page_rules() {
    assert_both_svg_paths_paint_like(
        "<style>rect{width:30px;height:25px}</style><svg width=40 height=30><rect style='width:20;height:10' fill=blue /></svg>",
        "<svg width=40 height=30><rect width=20 height=10 fill=blue /></svg>",
    );
}

#[test]
fn rollback_of_inline_svg_sizes_restores_the_presentation_attributes() {
    for inline in [
        "width:20px;height:10px",
        "width:20;height:10",
        "--w:20;--h:10;width:var(--w);height:var(--h)",
    ] {
        for rule in [
            "@layer rollback{#t{width:revert-layer!important;height:revert-layer!important}}",
            "#t{width:revert-layer!important;height:revert-layer!important}",
        ] {
            assert_both_svg_paths_paint_like(
                &format!(
                    "<style>{rule}</style><svg width=40 height=30><rect id=t width=5 height=6 style='{inline}' fill=blue /></svg>"
                ),
                "<svg width=40 height=30><rect width=5 height=6 fill=blue /></svg>",
            );
        }
    }
}

#[test]
fn svg_size_rollback_preserves_the_selected_boundary() {
    for property in [
        "width:KEYWORD!important;height:KEYWORD!important",
        "all:KEYWORD!important",
    ] {
        for (keyword, attributes, width, height) in [
            ("revert-layer", "width=5 height=6", 5, 6),
            ("revert-layer", "width='25%' height='50%'", 10, 15),
            ("revert-layer", "width='.5em' height='.6em'", 5, 6),
            ("revert-layer", "", 0, 0),
            ("revert", "width=5 height=6", 0, 0),
            ("revert", "", 0, 0),
        ] {
            let declarations = property.replace("KEYWORD", keyword);
            let body = format!(
                "<style>@layer rollback{{#t{{{declarations}}}}}</style><svg width=40 height=30><rect id=t {attributes} style='width:20;height:10' fill=blue /><circle cx=35 cy=20 r=2 fill=red /></svg>"
            );
            let reference = format!(
                "<svg width=40 height=30><rect width={width} height={height} fill=blue /><circle cx=35 cy=20 r=2 fill=red /></svg>"
            );
            assert_paints_like(&body, &reference);
            // The public helper supplies a 50x50 viewport, so retain relative
            // lengths when comparing that path with its native SVG source.
            let reference = if attributes.contains('%') {
                format!(
                    "<svg width=40 height=30><rect {attributes} fill=blue /><circle cx=35 cy=20 r=2 fill=red /></svg>"
                )
            } else {
                reference
            };
            assert_both_svg_paths_paint_like(&body, &reference);
        }
    }
}

#[test]
fn svg_size_rollback_keeps_lower_css_and_independent_axes() {
    for (css, inline, width, height) in [
        (
            "@layer low,rollback;@layer low{#t{width:7px!important;height:8px!important}}@layer rollback{#t{all:revert-layer!important}}",
            "width:20;height:10",
            7,
            8,
        ),
        (
            "#t{all:revert-layer}",
            "width:20!important;height:10!important",
            20,
            10,
        ),
        (
            "#t{width:revert-layer!important}",
            "width:20;height:10",
            5,
            10,
        ),
        (
            "#t{height:revert-layer!important}",
            "width:20;height:10",
            20,
            6,
        ),
        (
            "@layer low,rollback;@layer low{#t{width:revert!important;height:revert!important}}@layer rollback{#t{all:revert-layer!important}}",
            "width:20;height:10",
            0,
            0,
        ),
    ] {
        assert_both_svg_paths_paint_like(
            &format!(
                "<style>{css}</style><svg width=40 height=30><rect id=t width=5 height=6 style='{inline}' fill=blue /><circle cx=35 cy=20 r=2 fill=red /></svg>"
            ),
            &format!(
                "<svg width=40 height=30><rect width={width} height={height} fill=blue /><circle cx=35 cy=20 r=2 fill=red /></svg>"
            ),
        );
    }
}

#[test]
fn unitless_inline_svg_variables_reach_both_renderers() {
    assert_both_svg_paths_paint_like(
        "<style>rect{width:30px;height:25px;--w:20;--h:10}</style><svg width=40 height=30><rect style='width:var(--w);height:var(--h)' fill=blue /></svg>",
        "<svg width=40 height=30><rect width=20 height=10 fill=blue /></svg>",
    );
}

#[test]
fn unitless_inline_svg_variable_prefixes_wait_for_substitution() {
    for (style, size) in [
        (
            "--empty: ;width:20 var(--empty);height:10 var(--empty)",
            (20, 10),
        ),
        (
            "--tail:10px;width:20 var(--tail);height:10 var(--tail)",
            (0, 0),
        ),
        ("width:20 var(--missing);height:10 var(--missing)", (0, 0)),
    ] {
        assert_both_svg_paths_paint_like(
            &format!(
                "<style>#t{{width:30px;height:25px}}</style><svg width=40 height=30><rect id=t width=5 height=6 style='{style}' fill=blue /><circle cx=35 cy=20 r=2 fill=red /></svg>"
            ),
            &format!(
                "<svg width=40 height=30><rect width={} height={} fill=blue /><circle cx=35 cy=20 r=2 fill=red /></svg>",
                size.0, size.1
            ),
        );
    }
}

#[test]
fn unitless_inline_svg_variable_sizes_use_the_winning_declaration() {
    for (style, rule, size) in [
        (
            "width:var(--w);height:var(--h)",
            "width:30px!important;height:25px!important",
            (30, 25),
        ),
        (
            "width:var(--w)!important;height:var(--h)!important",
            "width:30px!important;height:25px!important",
            (20, 10),
        ),
        (
            "width:10px;width:var(--w);height:5px;height:var(--h)",
            "width:30px;height:25px",
            (20, 10),
        ),
    ] {
        assert_both_svg_paths_paint_like(
            &format!(
                "<style>rect{{{rule}}}</style><svg width=40 height=30><rect width=5 height=6 style='--w:20;--h:10;{style}' fill=blue /></svg>"
            ),
            &format!(
                "<svg width=40 height=30><rect width={} height={} fill=blue /></svg>",
                size.0, size.1
            ),
        );
    }
}

#[track_caller]
fn assert_both_svg_paths_paint_like(body: &str, reference: &str) {
    assert_paints_like(body, reference);
    let expected = public_svg_raster(reference);
    assert_ne!(differences(&expected, &public_svg_raster("<svg />")), 0);
    assert_eq!(
        differences(&public_svg_raster(body), &expected),
        0,
        "{body}"
    );
}

#[test]
fn unitless_inline_svg_invalid_variables_do_not_revive_presentation_sizes() {
    for value in ["-20", "20 junk", "calc(20)"] {
        assert_both_svg_paths_paint_like(
            &format!(
                "<style>#t{{width:30px;height:25px}}</style><svg width=40 height=30><rect id=t width=5 height=6 style='--n:{value};width:var(--n);height:var(--n)' fill=blue /><circle cx=35 cy=20 r=2 fill=red /></svg>"
            ),
            "<svg width=40 height=30><circle cx=35 cy=20 r=2 fill=red /></svg>",
        );
    }
}

#[test]
fn native_svg_filter_subregions_in_bounding_box_units_paint_as_the_box_they_name() {
    // A quarter and a half of the 20 by 20 box at 4, 4 is the square from 9 of
    // 10 by 10, whatever primitive it is the subregion of.
    for (fractions, user_space) in [
        (
            "<feColorMatrix type=matrix values='0 0 0 0 1  0 0 0 0 0  0 0 0 0 0  0 0 0 1 0' x=25% y=25% width=50% height=50% />",
            "<feColorMatrix type=matrix values='0 0 0 0 1  0 0 0 0 0  0 0 0 0 0  0 0 0 1 0' x=9 y=9 width=10 height=10 />",
        ),
        (
            "<feGaussianBlur stdDeviation=0 x=0.25 y=0.25 width=0.5 height=0.5 />",
            "<feGaussianBlur stdDeviation=0 x=9 y=9 width=10 height=10 />",
        ),
        (
            // The values that are left out are the ones of the filter region.
            "<feFlood flood-color=red x=25% y=25% />",
            "<feFlood flood-color=red x=9 y=9 width=24 height=24 />",
        ),
    ] {
        assert_both_svg_paths_paint_like(
            &format!(
                "<svg width=40 height=30><filter id=f primitiveUnits=objectBoundingBox>{fractions}</filter><rect x=4 y=4 width=20 height=20 fill=green filter='url(#f)' /></svg>"
            ),
            &format!(
                "<svg width=40 height=30><filter id=f primitiveUnits=userSpaceOnUse>{user_space}</filter><rect x=4 y=4 width=20 height=20 fill=green filter='url(#f)' /></svg>"
            ),
        );
    }
}

#[test]
fn native_svg_geometry_attributes_that_are_math_functions_paint_as_their_value() {
    for (calculated, plain) in [
        (
            "<rect width=\"calc(5)\" height=\"calc(6)\" fill=blue /><circle cx=35 cy=20 r=2 fill=red />",
            "<rect width=5 height=6 fill=blue /><circle cx=35 cy=20 r=2 fill=red />",
        ),
        (
            "<rect width=\"calc(5px)\" height=\"min(6px, 9px)\" fill=blue />",
            "<rect width=5 height=6 fill=blue />",
        ),
        (
            "<rect x=\"calc(1px + 2px)\" y=\"max(1, 2)\" width=\"calc(2 * 3px)\" height=\"clamp(1px, 8px, 6px)\" fill=blue />",
            "<rect x=3 y=2 width=6 height=6 fill=blue />",
        ),
        (
            "<rect width=20 height=20 rx=\"calc(2px + 2px)\" ry=\"calc(4)\" fill=blue />",
            "<rect width=20 height=20 rx=4 ry=4 fill=blue />",
        ),
        (
            "<circle cx=\"calc(30px + 5px)\" cy=\"min(20, 25)\" r=\"calc(1px * 2)\" fill=red />",
            "<circle cx=35 cy=20 r=2 fill=red />",
        ),
        (
            "<ellipse cx=\"calc(20px)\" cy=\"calc(15px)\" rx=\"round(up, 7.5px, 5px)\" ry=\"calc(sqrt(25) * 1px)\" fill=red />",
            "<ellipse cx=20 cy=15 rx=10 ry=5 fill=red />",
        ),
        (
            "<line x1=\"calc(2px)\" y1=\"calc(2px)\" x2=\"max(20px, 30px)\" y2=\"calc(4px * 5)\" stroke=blue stroke-width=\"calc(1px + 2px)\" />",
            "<line x1=2 y1=2 x2=30 y2=20 stroke=blue stroke-width=3 />",
        ),
        (
            "<line x1=2 y1=2 x2=30 y2=2 stroke=blue stroke-width=2 stroke-dasharray=\"4 4\" stroke-dashoffset=\"calc(1px + 1px)\" />",
            "<line x1=2 y1=2 x2=30 y2=2 stroke=blue stroke-width=2 stroke-dasharray=\"4 4\" stroke-dashoffset=2 />",
        ),
        (
            "<svg x=\"calc(10px)\" y=\"calc(5px)\" width=\"calc(10px)\" height=\"calc(10px)\"><rect width=20 height=20 fill=blue /></svg>",
            "<svg x=10 y=5 width=10 height=10><rect width=20 height=20 fill=blue /></svg>",
        ),
        (
            "<defs><linearGradient id=g gradientUnits=userSpaceOnUse x1=\"calc(0px)\" x2=\"calc(10px * 4)\" y1=0 y2=0><stop offset=0 stop-color=red /><stop offset=1 stop-color=blue /></linearGradient></defs><rect width=40 height=30 fill=url(#g) />",
            "<defs><linearGradient id=g gradientUnits=userSpaceOnUse x1=0 x2=40 y1=0 y2=0><stop offset=0 stop-color=red /><stop offset=1 stop-color=blue /></linearGradient></defs><rect width=40 height=30 fill=url(#g) />",
        ),
        (
            "<style>rect{width:calc(5px);height:calc(6px)}</style><rect fill=blue />",
            "<rect width=5 height=6 fill=blue />",
        ),
        (
            "<rect style=\"width:calc(5px);height:min(6px, 8px)\" fill=blue />",
            "<rect width=5 height=6 fill=blue />",
        ),
        // The declaration takes the place of the attribute.
        (
            "<rect width=\"calc(9px)\" height=\"calc(9px)\" style=\"width:calc(2px + 3px)\" fill=blue />",
            "<rect width=5 height=9 fill=blue />",
        ),
    ] {
        assert_both_svg_paths_paint_like(
            &format!("<svg width=40 height=30>{calculated}</svg>"),
            &format!("<svg width=40 height=30>{plain}</svg>"),
        );
    }
}

#[test]
fn native_svg_root_size_that_is_a_math_function_paints_as_its_value() {
    assert_both_svg_paths_paint_like(
        "<svg width=\"calc(40px)\" height=\"calc(30px)\"><rect width=5 height=6 fill=blue /><circle cx=35 cy=20 r=2 fill=red /></svg>",
        "<svg width=40 height=30><rect width=5 height=6 fill=blue /><circle cx=35 cy=20 r=2 fill=red /></svg>",
    );
}

#[test]
fn native_svg_geometry_that_a_page_stylesheet_gives_as_math_functions_paints_as_its_value() {
    for (rule, body, plain) in [
        (
            "rect{width:calc(5px);height:calc(6px)}",
            "<rect fill=blue />",
            "<rect width=5 height=6 fill=blue />",
        ),
        (
            "rect{x:calc(1px + 2px);y:calc(2px)}",
            "<rect width=5 height=6 fill=blue />",
            "<rect x=3 y=2 width=5 height=6 fill=blue />",
        ),
        (
            "circle{r:calc(2px)}",
            "<circle cx=35 cy=20 fill=red />",
            "<circle cx=35 cy=20 r=2 fill=red />",
        ),
        (
            "circle{r:min(2px, 5px)}",
            "<circle cx=35 cy=20 fill=red />",
            "<circle cx=35 cy=20 r=2 fill=red />",
        ),
    ] {
        assert_both_svg_paths_paint_like(
            &format!("<style>{rule}</style><svg width=40 height=30>{body}</svg>"),
            &format!("<svg width=40 height=30>{plain}</svg>"),
        );
    }
}

#[test]
fn a_font_relative_stroke_width_attribute_in_a_used_definition_follows_each_instance() {
    assert_paints_like(
        "<svg width=50 height=50><defs><path id=p d='M0 10h50' stroke=black stroke-width=1em /></defs><use href='#p' style='font-size:10px' /><use href='#p' y='30' style='font-size:20px' /></svg>",
        "<svg width=50 height=50><path d='M0 10h50' stroke=black stroke-width=10 /><path d='M0 40h50' stroke=black stroke-width=20 /></svg>",
    );
}

#[test]
fn an_inherited_stroke_width_from_a_declarer_in_the_definition_takes_the_font_size_of_the_use() {
    assert_paints_like(
        "<style>.a{stroke:black;stroke-width:2em}.p{font-size:10px;stroke-width:inherit}</style><svg width=50 height=50><defs><g id=o class=a><path class=p d='M0 25h50' /></g></defs><use href='#o' style='font-size:20px' /></svg>",
        "<svg width=50 height=50><path d='M0 25h50' stroke=black stroke-width=40 /></svg>",
    );
}

#[test]
fn a_font_relative_dash_array_attribute_in_a_used_definition_follows_each_instance() {
    assert_paints_like(
        "<svg width=50 height=50><defs><path id=p d='M0 10h50' stroke=black stroke-width=4 stroke-dasharray='1em 1em' /></defs><use href='#p' style='font-size:5px' /><use href='#p' y='30' style='font-size:10px' /></svg>",
        "<svg width=50 height=50><path d='M0 10h50' stroke=black stroke-width=4 stroke-dasharray='5 5' /><path d='M0 40h50' stroke=black stroke-width=4 stroke-dasharray='10 10' /></svg>",
    );
}

#[test]
fn an_inherited_stroke_width_from_an_attribute_in_a_used_definition_takes_the_font_size_of_the_use()
{
    assert_paints_like(
        "<style>.p{font-size:5px;stroke-width:inherit}</style><svg width=50 height=50><defs><g id=o stroke=black stroke-width=2em><path class=p d='M0 25h50' /></g></defs><use href='#o' style='font-size:20px' /></svg>",
        "<svg width=50 height=50><path d='M0 25h50' stroke=black stroke-width=40 /></svg>",
    );
}

#[test]
fn an_inheriting_child_with_a_smaller_font_size_still_gets_the_width_at_the_font_size_of_the_use() {
    // The group has no font size of its own, so the 10px of the page is the
    // size it has outside the instance, and the child's 5px is another one.
    assert_paints_like(
        "<style>.a{stroke:black;stroke-width:2em}.p{font-size:5px;stroke-width:inherit}</style><svg width=50 height=50><defs><g id=o class=a><path class=p d='M0 25h50' /></g></defs><use href='#o' style='font-size:20px' /></svg>",
        "<svg width=50 height=50><path d='M0 25h50' stroke=black stroke-width=40 /></svg>",
    );
}

#[test]
fn each_instance_of_a_definition_inherits_the_width_at_its_own_font_size() {
    assert_paints_like(
        "<style>.a{stroke:black;stroke-width:1em}.p{font-size:5px;stroke-width:inherit}</style><svg width=50 height=50><defs><g id=o class=a><path class=p d='M0 10h50' /></g></defs><use href='#o' style='font-size:10px' /><use href='#o' y='30' style='font-size:20px' /></svg>",
        "<svg width=50 height=50><path d='M0 10h50' stroke=black stroke-width=10 /><path d='M0 40h50' stroke=black stroke-width=20 /></svg>",
    );
}

#[test]
fn an_attribute_of_the_inheriting_child_does_not_win_over_the_inherited_width() {
    assert_paints_like(
        "<style>.a{stroke:black;font-size:20px;stroke-width:2em}.p{font-size:10px;stroke-width:inherit}</style><svg width=50 height=50><defs><g id=o class=a><path class=p stroke-width=3 d='M0 25h50' /></g></defs><use href='#o' /></svg>",
        "<svg width=50 height=50><path d='M0 25h50' stroke=black stroke-width=40 /></svg>",
    );
}

#[test]
fn a_definition_drawn_in_place_and_by_a_use_resolves_a_stroke_width_attribute_in_each_place() {
    assert_paints_like(
        "<svg width=50 height=50><path id=p d='M0 10h50' stroke=black stroke-width=1em /><use href='#p' y='30' style='font-size:20px' /></svg>",
        "<svg width=50 height=50><path d='M0 10h50' stroke=black stroke-width=10 /><path d='M0 40h50' stroke=black stroke-width=20 /></svg>",
    );
}

#[test]
fn a_stroke_width_attribute_with_an_upper_case_unit_follows_each_instance() {
    // The unit is read without regard to case, as a browser reads it; the
    // renderer reads only lower case, so the attribute is not left to it.
    assert_paints_like(
        "<svg width=50 height=50><defs><path id=p d='M0 10h50' stroke=black stroke-width=1EM /></defs><use href='#p' style='font-size:10px' /><use href='#p' y='30' style='font-size:20px' /></svg>",
        "<svg width=50 height=50><path d='M0 10h50' stroke=black stroke-width=10 /><path d='M0 40h50' stroke=black stroke-width=20 /></svg>",
    );
    assert_paints_like(
        "<svg width=50 height=50><path id=p d='M0 10h50' stroke=black stroke-width=1EM /><use href='#p' y='30' style='font-size:20px' /></svg>",
        "<svg width=50 height=50><path d='M0 10h50' stroke=black stroke-width=10 /><path d='M0 40h50' stroke=black stroke-width=20 /></svg>",
    );
}

#[test]
fn a_basic_shape_clip_path_attribute_clips_a_shape_to_its_box() {
    assert_paints_like(
        "<svg width=20 height=20><rect x=2 y=2 width=16 height=16 fill=blue clip-path='inset(4px)' /></svg>",
        "<svg width=20 height=20><rect x=6 y=6 width=8 height=8 fill=blue /></svg>",
    );
}

#[test]
fn an_absolutely_positioned_svg_root_is_clipped_by_its_clip_path() {
    assert_paints_like(
        "<svg width=20 height=20 style='position:absolute;left:0;top:0;clip-path:inset(4px)'><rect width=20 height=20 fill=blue /></svg>",
        "<svg width=20 height=20 style='position:absolute;left:0;top:0'><rect x=4 y=4 width=12 height=12 fill=blue /></svg>",
    );
}

#[test]
fn an_svg_root_on_a_line_is_clipped_by_its_clip_path() {
    assert_paints_like(
        "<p style='margin:0;line-height:0'><svg width=20 height=20 style='clip-path:inset(4px)'><rect width=20 height=20 fill=blue /></svg></p>",
        "<p style='margin:0;line-height:0'><svg width=20 height=20><rect x=4 y=4 width=12 height=12 fill=blue /></svg></p>",
    );
}

#[test]
fn the_filter_of_an_svg_root_applies_once() {
    // The page draws the filter around the SVG, whichever rule declares it,
    // and the SVG's own picture holds none.
    for display in ["block", "inline"] {
        for (sheet, own) in [
            ("", "filter:hue-rotate(90deg)"),
            ("svg{filter:hue-rotate(90deg)}", ""),
            ("", "'><style>svg{filter:hue-rotate(90deg)}</style><g a='"),
        ] {
            let body = format!(
                "<style>{sheet}</style><svg width=20 height=20 style='display:{display};{own}'><rect width=20 height=20 fill=red /></svg>"
            );
            assert_eq!(filtered_layers(&body), 1, "{body}");
            let painted = raster(&body);
            let center = (5 * 50 + 5) * 4;
            assert_eq!(painted[center..center + 4], [255, 0, 0, 255], "{body}");
        }
    }
}

fn filtered_layers(body: &str) -> usize {
    painted(body)
        .commands
        .iter()
        .filter(
            |command| matches!(command, RenderCommand::PushLayer(layer) if layer.filter.is_some()),
        )
        .count()
}

#[test]
fn an_svg_root_filter_naming_a_filter_element_is_drawn_by_the_svg() {
    let painted = raster(
        "<svg width=20 height=20 style='display:block;filter:url(#f)'><filter id=f><feFlood flood-color=lime /></filter><rect width=20 height=20 fill=red /></svg>",
    );
    let center = (5 * 50 + 5) * 4;
    let pixel = &painted[center..center + 4];
    assert!(pixel[0] < 8 && pixel[1] > 240, "{pixel:?}");
    assert_eq!(
        filtered_layers(
            "<svg width=20 height=20 style='display:block;filter:url(#f)'><filter id=f><feFlood flood-color=lime /></filter></svg>"
        ),
        0
    );
}

#[test]
fn a_page_rule_clips_an_svg_descendant_to_its_basic_shape() {
    let pixels = raster(
        "<style>.clip{clip-path:circle(1em)}svg{font-size:10px}</style>\
         <svg width=50 height=50><rect class=clip clip-path='inset(0)' width=40 height=40 \
         fill='rgb(0,255,0)'/></svg>",
    );
    let pixel = |x: usize, y: usize| &pixels[(y * 50 + x) * 4..][..4];
    // The page's circle replaces the element's own inset.
    assert_eq!(pixel(20, 20), &[0, 255, 0, 255]);
    assert_eq!(pixel(3, 3), &[255, 255, 255, 255]);
    let pixels = raster(
        "<style>.clip{clip-path:path('M0 20H40V40H0Z')}</style>\
         <svg width=50 height=50><rect class=clip y=-20 width=40 height=60 \
         fill='rgb(0,255,0)'/></svg>",
    );
    let pixel = |x: usize, y: usize| &pixels[(y * 50 + x) * 4..][..4];
    // The path counts from the corner of the box.
    assert_eq!(pixel(20, 10), &[0, 255, 0, 255]);
    assert_eq!(pixel(20, 30), &[255, 255, 255, 255]);
    // A viewport length is of the page, 50px wide, and a reference reaches a
    // clip path of the SVG.
    for clip in ["circle(20vw at 20px 20px)", "url(#c)"] {
        let pixels = raster(&format!(
            "<style>.clip{{clip-path:{clip}}}</style><svg width=50 height=50>\
             <clipPath id=c><circle cx=20 cy=20 r=10 /></clipPath><rect class=clip \
             width=40 height=40 fill='rgb(0,255,0)'/></svg>"
        ));
        let pixel = |x: usize, y: usize| &pixels[(y * 50 + x) * 4..][..4];
        assert_eq!(pixel(20, 20), &[0, 255, 0, 255], "{clip}");
        assert_eq!(pixel(20, 33), &[255, 255, 255, 255], "{clip}");
        assert_eq!(pixel(20, 28), &[0, 255, 0, 255], "{clip}");
    }
}
