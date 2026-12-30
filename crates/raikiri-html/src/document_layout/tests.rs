use super::*;
mod contents_named_string_tests;
mod inline_svg_storage_tests;
mod left_out_tests;
mod target_counter_tests;
use raikiri_traits::{NodeId, NodeKind, PaintRect, PaintTransform};

fn dom(html: &str) -> crate::HtmlDocument {
    crate::parse_html_with_resources(html.as_bytes(), &crate::RenderResources::new())
        .expect("parse")
}

fn find(view: &DomView<'_>, node: NodeId, name: &str) -> Option<NodeId> {
    if view.local_name(node) == Some(name) {
        return Some(node);
    }
    view.children(node)
        .find_map(|child| find(view, child, name))
}

/// The prepared source of an inline SVG root and where it is placed.
struct PreparedSvgView {
    source: String,
    viewport: PaintRect,
    host_opacity: Option<f32>,
}

fn prepared_svg(
    page: &Page<'_>,
    fragment: &Fragment<'_>,
) -> Result<Option<PreparedSvgView>, raikiri_svg::SvgError> {
    Ok(page
        .prepared_inline_svg(fragment)?
        .map(|(viewport, prepared)| PreparedSvgView {
            source: prepared.source.to_string(),
            viewport,
            host_opacity: prepared.host_opacity,
        }))
}

#[test]
fn dom_view_walks_structure_and_attributes() {
    let doc = dom(r#"<p id="x" class="c">He<b>ll</b>o</p><svg><g></g></svg>"#);
    let view = DomView::new(doc.dom());
    let p = find(&view, view.root(), "p").expect("p");
    assert_eq!(view.kind(p), Some(NodeKind::Element));
    assert_eq!(view.attr(p, "id"), Some("x"));
    assert_eq!(
        view.namespace(p),
        None,
        "HTML namespace uses the None fast path"
    );
    let b = find(&view, p, "b").expect("b");
    assert_eq!(view.parent(b), Some(p));
    assert_eq!(view.text_content(p), "Hello");
    let g = find(&view, view.root(), "g").expect("g");
    assert_eq!(view.namespace(g), Some("http://www.w3.org/2000/svg"));
}

#[test]
fn dom_view_text_content_inserts_spaces_at_block_boundaries() {
    let doc = dom("<a href=x><div>foo</div><div>bar</div></a>");
    let view = DomView::new(doc.dom());
    let a = find(&view, view.root(), "a").expect("a");
    assert_eq!(view.text_content(a), "foo bar");
}

#[test]
fn dom_view_is_total_on_out_of_range_ids() {
    let doc = dom("<p>x</p>");
    let view = DomView::new(doc.dom());
    let bad = NodeId(1_000_000);
    assert_eq!(view.kind(bad), None);
    assert_eq!(view.parent(bad), None);
    assert_eq!(view.children(bad).count(), 0);
    assert_eq!(view.local_name(bad), None);
    assert_eq!(view.attr(bad, "id"), None);
    assert_eq!(view.text(bad), None);
    assert_eq!(view.text_content(bad), "");
}

use raikiri_traits::{
    AbortController, ConsumerPropertyEvent, ConsumerPropertyObserver, LayoutConfig, PageDefaults,
    RenderError,
};

const PAGED: &str = "<style>\
    @page { size: 300px 200px; margin: 20px; border: 3px solid black; padding: 4px }\
    @page :first { size: 260px 200px }\
    p { margin: 0; height: 90px }\
    </style><p>aaa bbb ccc</p><p>ddd</p><p>eee fff</p>";

fn completed(status: LayoutStatus) -> DocumentLayout {
    match status {
        LayoutStatus::Completed(layout) => layout,
        other => panic!(
            "expected Completed, got {:?}",
            std::mem::discriminant(&other)
        ),
    }
}

#[test]
fn inline_svg_root_font_attributes_join_the_host_cascade() {
    for (attributes, css, size, family) in [
        (
            "font-size='24' font-family='Missing, Noto Sans Mono'",
            "",
            24.0,
            "Missing",
        ),
        (
            "font-size='2em' font-family='Noto Sans Mono'",
            "",
            24.0,
            "Noto Sans Mono",
        ),
        ("font-size='200%'", "", 24.0, "serif"),
        (
            "font-size='24px' font-family='Missing'",
            "@layer x{svg{font-size:18px;font-family:serif}}",
            18.0,
            "serif",
        ),
        ("font-size='-1'", "", 12.0, "serif"),
        ("font-size='1e999'", "", 12.0, "serif"),
        ("font-size='invalid'", "", 12.0, "serif"),
        ("font-size='24px trailing'", "", 12.0, "serif"),
    ] {
        let document = dom(&format!(
            "<style>@page{{size:200px 150px;margin:0}}body{{margin:0;font-size:12px}}svg{{display:block}}{css}</style><svg width='100' height='40' {attributes}><text y='30'>TEST</text></svg>"
        ));
        let layout = completed(
            layout(
                &document,
                PageDefaults::default(),
                LayoutConfig::default(),
                LayoutOptions::new(),
            )
            .unwrap(),
        );
        let page = layout.page(0).unwrap();
        let fragment = page
            .fragments()
            .find(|f| page.dom().local_name(f.node()) == Some("svg"))
            .unwrap();
        let computed = page.computed(fragment.node()).unwrap();
        assert_eq!(computed.font_size.0, size, "{attributes} / {css}");
        assert_eq!(computed.font_family[0].as_str(), family);
    }
}

#[test]
fn inline_svg_exports_resolved_font_weight_and_style() {
    for (css, attrs, weight, style) in [
        (
            "body{font-weight:700;font-style:italic}",
            "",
            700.0,
            "italic",
        ),
        (
            "body{font-weight:700;font-style:italic}svg{font-weight:400;font-style:normal}",
            "",
            400.0,
            "normal",
        ),
        (
            "",
            "font-weight='600' font-style='oblique'",
            600.0,
            "oblique",
        ),
        (
            "@layer x{svg{font-weight:500;font-style:normal}}",
            "font-weight='600' font-style='italic'",
            500.0,
            "normal",
        ),
        (
            "body{font-weight:400}svg{font-weight:bolder;font-style:inherit}",
            "",
            700.0,
            "normal",
        ),
        (
            "body{font-style:oblique}svg{font:italic bold 12px serif !important}",
            "",
            700.0,
            "italic",
        ),
    ] {
        let result = laid_out(&format!(
            "<style>@page{{size:100px 100px;margin:0}}svg{{display:block}}{css}</style><svg width='60' height='30' {attrs}><text y='20'>Font</text></svg>"
        ));
        let page = result.page(0).unwrap();
        let fragment = page
            .fragments()
            .find(|f| page.dom().local_name(f.node()) == Some("svg"))
            .unwrap();
        let computed = page.computed(fragment.node()).unwrap();
        assert_eq!(computed.font_weight, weight, "host weight: {css} / {attrs}");
        assert_eq!(computed.font_style.as_css_str(), style);
        let payload = prepared_svg(&page, &fragment).unwrap().unwrap();
        let standalone = laid_out(&payload.source);
        let standalone_page = standalone.page(0).unwrap();
        let root = standalone_page
            .fragments()
            .find(|f| standalone_page.dom().local_name(f.node()) == Some("svg"))
            .unwrap();
        let exported = standalone_page.computed(root.node()).unwrap();
        assert_eq!(
            exported.font_weight, weight,
            "exported weight: {css} / {attrs}"
        );
        assert_eq!(exported.font_style.as_css_str(), style);
    }
}

#[test]
fn inline_svg_hidden_root_keeps_explicitly_visible_descendants() {
    let result = laid_out(
        "<style>@page{size:100px 100px;margin:0}svg{display:block;visibility:hidden}</style><svg width='20' height='10'><rect width='10' height='10' fill='red'/><rect x='10' width='10' height='10' fill='blue' visibility='visible'/></svg>",
    );
    let page = result.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    let payload = prepared_svg(&page, &fragment)
        .unwrap()
        .expect("hidden roots can have visible descendants");
    let prepared = raikiri_svg::SvgDocument::parse(payload.source.as_bytes()).unwrap();
    let image = prepared
        .rasterize(
            raikiri_svg::SvgViewport {
                width: 20.0,
                height: 10.0,
            },
            raikiri_svg::SvgRootStyle::default(),
            None,
        )
        .unwrap();
    assert_eq!(&image.rgba[..4], &[0, 0, 0, 0]);
    assert_eq!(&image.rgba[10 * 4..11 * 4], &[0, 0, 255, 255]);
}

#[test]
fn inline_svg_export_carries_the_stylesheet_fill_of_the_root() {
    let result = laid_out(
        "<style>@page{size:100px 100px;margin:0}svg{display:block;fill:blue}</style><svg width='20' height='20'><rect x='4' y='4' width='12' height='12'/><rect x='16' width='4' height='4' fill='red'/></svg>",
    );
    let page = result.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    let payload = prepared_svg(&page, &fragment).unwrap().unwrap();
    let prepared = raikiri_svg::SvgDocument::parse(payload.source.as_bytes()).unwrap();
    let image = prepared
        .rasterize(
            raikiri_svg::SvgViewport {
                width: 20.0,
                height: 20.0,
            },
            raikiri_svg::SvgRootStyle::default(),
            None,
        )
        .unwrap();
    let pixel = |x: usize, y: usize| &image.rgba[(y * 20 + x) * 4..(y * 20 + x) * 4 + 4];
    assert_eq!(pixel(10, 10), &[0, 0, 255, 255], "inherited from the root");
    assert_eq!(pixel(18, 2), &[255, 0, 0, 255], "its own attribute wins");
}

#[test]
fn inline_svg_export_resolves_a_variable_in_a_fill_attribute() {
    let result = laid_out(
        "<style>@page{size:100px 100px;margin:0}svg{display:block}</style><div style='--paint:blue'><svg width='20' height='20'><rect x='4' y='4' width='12' height='12' fill='var(--paint)'/></svg></div>",
    );
    let page = result.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    let payload = prepared_svg(&page, &fragment).unwrap().unwrap();
    let prepared = raikiri_svg::SvgDocument::parse(payload.source.as_bytes()).unwrap();
    let image = prepared
        .rasterize(
            raikiri_svg::SvgViewport {
                width: 20.0,
                height: 20.0,
            },
            raikiri_svg::SvgRootStyle::default(),
            None,
        )
        .unwrap();
    let pixel = |x: usize, y: usize| &image.rgba[(y * 20 + x) * 4..(y * 20 + x) * 4 + 4];
    assert_eq!(pixel(10, 10), &[0, 0, 255, 255], "the variable's color");
}

#[test]
fn inline_svg_export_carries_the_fill_and_dashes_of_an_html_ancestor() {
    let result = laid_out(
        "<style>@page{size:100px 100px;margin:0}svg{display:block}div{fill:blue;stroke:lime;stroke-width:4px;stroke-dasharray:20 20}</style><div><svg width='20' height='20'><rect x='4' y='4' width='12' height='12'/></svg></div>",
    );
    let page = result.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    let payload = prepared_svg(&page, &fragment).unwrap().unwrap();
    let prepared = raikiri_svg::SvgDocument::parse(payload.source.as_bytes()).unwrap();
    let image = prepared
        .rasterize(
            raikiri_svg::SvgViewport {
                width: 20.0,
                height: 20.0,
            },
            raikiri_svg::SvgRootStyle::default(),
            None,
        )
        .unwrap();
    let pixel = |x: usize, y: usize| &image.rgba[(y * 20 + x) * 4..(y * 20 + x) * 4 + 4];
    assert_eq!(pixel(10, 10), &[0, 0, 255, 255], "the inherited fill");
    assert_eq!(
        pixel(10, 2),
        &[0, 255, 0, 255],
        "the first dash of the top edge"
    );
    assert_eq!(pixel(10, 17), &[0, 0, 0, 0], "a gap of the bottom edge");
}

#[test]
fn inline_svg_export_carries_stylesheet_fill_and_stroke() {
    let result = laid_out(
        "<style>@page{size:100px 100px;margin:0}svg{display:block}rect{fill:blue;stroke:lime;stroke-width:4px}</style><svg width='20' height='20'><rect x='4' y='4' width='12' height='12' fill='red' stroke='red'/></svg>",
    );
    let page = result.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    let payload = prepared_svg(&page, &fragment).unwrap().unwrap();
    let prepared = raikiri_svg::SvgDocument::parse(payload.source.as_bytes()).unwrap();
    let image = prepared
        .rasterize(
            raikiri_svg::SvgViewport {
                width: 20.0,
                height: 20.0,
            },
            raikiri_svg::SvgRootStyle::default(),
            None,
        )
        .unwrap();
    let pixel = |x: usize, y: usize| &image.rgba[(y * 20 + x) * 4..(y * 20 + x) * 4 + 4];
    assert_eq!(pixel(10, 10), &[0, 0, 255, 255], "the fill");
    assert_eq!(pixel(3, 10), &[0, 255, 0, 255], "the stroke");
}

/// Every property the cascade exports for an inline SVG is one the SVG
/// backend accepts, on the root and on a descendant.
#[test]
fn the_svg_backend_accepts_every_painting_property_the_cascade_exports() {
    let source = "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'><rect width='5' height='5'/></svg>";
    let svg = raikiri_svg::SvgDocument::parse(source.as_bytes()).unwrap();
    for (_, name, _) in raikiri_style::PropertyKey::SVG_PRESENTATION {
        let declarations = format!("{name}:inherit!important");
        for element_index in [0, 1] {
            let elements = [raikiri_svg::SvgElementStyle {
                element_index,
                declarations: &declarations,
            }];
            svg.styled_source_with_resolved_styles(
                raikiri_svg::SvgViewport {
                    width: 20.0,
                    height: 20.0,
                },
                raikiri_svg::SvgRootStyle::default(),
                [0, 0, 0, 255],
                raikiri_svg::SvgRootFont {
                    size: 12.0,
                    family: "sans-serif",
                    weight: 400.0,
                    style: "normal",
                },
                &elements,
            )
            .unwrap_or_else(|error| panic!("{name} on element {element_index}: {error}"));
        }
    }
}

#[test]
fn inline_svg_export_carries_stylesheet_dashes_and_fill_rule() {
    let result = laid_out(
        "<style>@page{size:100px 100px;margin:0}svg{display:block}path.line{fill:none;stroke:blue;stroke-width:4px;stroke-dasharray:4 4}path.ring{fill:lime;fill-rule:evenodd}</style><svg width='20' height='20'><path class='line' d='M0 2h20'/><path class='ring' d='M2 6h16v12h-16z M6 9h8v6h-8z'/></svg>",
    );
    let page = result.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    let payload = prepared_svg(&page, &fragment).unwrap().unwrap();
    let prepared = raikiri_svg::SvgDocument::parse(payload.source.as_bytes()).unwrap();
    let image = prepared
        .rasterize(
            raikiri_svg::SvgViewport {
                width: 20.0,
                height: 20.0,
            },
            raikiri_svg::SvgRootStyle::default(),
            None,
        )
        .unwrap();
    let pixel = |x: usize, y: usize| &image.rgba[(y * 20 + x) * 4..(y * 20 + x) * 4 + 4];
    assert_eq!(pixel(2, 2), &[0, 0, 255, 255], "inside a dash");
    assert_eq!(pixel(6, 2)[3], 0, "inside a gap");
    assert_eq!(pixel(4, 12), &[0, 255, 0, 255], "the ring");
    assert_eq!(pixel(10, 12)[3], 0, "the hole the even-odd rule opens");
}

#[test]
fn inline_svg_presentation_dimensions_yield_to_layered_author_css() {
    let document = dom(
        "<style>@page{size:200px 100px;margin:0}body{margin:0}svg{display:block}@layer x{svg{width:30px;height:15px}}</style><svg width='10' height='10'><rect width='10' height='10'/></svg>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let page = layout.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    let viewport = prepared_svg(&page, &fragment).unwrap().unwrap().viewport;
    assert_eq!((viewport.width, viewport.height), (30.0, 15.0));
}

#[test]
fn inline_svg_root_color_is_resolved_before_standalone_rendering() {
    for (css, attrs, expected) in [
        ("body{color:blue}", "color='inherit'", [0, 0, 255, 255]),
        ("svg{color:blue}", "color='red'", [0, 0, 255, 255]),
        ("", "color='red'", [255, 0, 0, 255]),
        (
            "body{color:blue}svg{color:revert}",
            "color='red'",
            [0, 0, 255, 255],
        ),
        (
            "@layer x{svg{color:blue;all:revert-layer}}",
            "color='red'",
            [255, 0, 0, 255],
        ),
        (
            "body{color:blue}",
            "style='color:inherit'",
            [0, 0, 255, 255],
        ),
    ] {
        let document = dom(&format!(
            "<style>@page{{size:200px 100px;margin:0}}body{{margin:0}}svg{{display:block}}{css}</style><svg width='10' height='10' {attrs}><rect width='10' height='10' fill='currentColor'/></svg>"
        ));
        let layout = completed(
            layout(
                &document,
                PageDefaults::default(),
                LayoutConfig::default(),
                LayoutOptions::new(),
            )
            .unwrap(),
        );
        let page = layout.page(0).unwrap();
        let fragment = page
            .fragments()
            .find(|f| page.dom().local_name(f.node()) == Some("svg"))
            .unwrap();
        let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
        let prepared = raikiri_svg::SvgDocument::parse(svg.source.as_bytes()).unwrap();
        let image = prepared
            .rasterize(
                raikiri_svg::SvgViewport {
                    width: svg.viewport.width,
                    height: svg.viewport.height,
                },
                raikiri_svg::SvgRootStyle::default(),
                None,
            )
            .unwrap();
        assert_eq!(&image.rgba[..4], &expected, "{css} / {attrs}");
        let computed = page.computed(fragment.node()).unwrap().color;
        assert_eq!([computed.r, computed.g, computed.b, computed.a], expected);
    }
}

#[test]
fn inline_svg_resolved_root_color_keeps_original_selector_matches() {
    let document = dom(
        "<style>@page{size:200px 100px;margin:0}body{margin:0}svg{display:block;color:blue}</style><svg width='10' height='10' color='red'><style>svg[color=red] rect {fill:green}</style><rect width='10' height='10' fill='currentColor'/></svg>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let page = layout.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
    let prepared = raikiri_svg::SvgDocument::parse(svg.source.as_bytes()).unwrap();
    let image = prepared
        .rasterize(
            raikiri_svg::SvgViewport {
                width: 10.0,
                height: 10.0,
            },
            raikiri_svg::SvgRootStyle::default(),
            None,
        )
        .unwrap();
    assert_eq!(&image.rgba[..4], &[0, 128, 0, 255]);
}

#[test]
fn inline_svg_attribute_dimensions_define_the_viewport_before_css_overrides() {
    for (css, width, height) in [
        ("", 60.0, 40.0),
        ("width:90px", 90.0, 40.0),
        ("height:20px", 60.0, 20.0),
        ("width:20px;height:10px", 20.0, 10.0),
    ] {
        let document = dom(&format!(
            "<style>@page {{size:200px 150px;margin:0}} body {{margin:0}} svg {{display:block;{css}}}</style><svg width='60' height='40'><rect width='60' height='40'/></svg>"
        ));
        let layout = completed(
            layout(
                &document,
                PageDefaults::default(),
                LayoutConfig::default(),
                LayoutOptions::new(),
            )
            .unwrap(),
        );
        assert_eq!(layout.pages().count(), 1);
        let page = layout.page(0).unwrap();
        let fragment = page
            .fragments()
            .find(|f| page.dom().local_name(f.node()) == Some("svg"))
            .unwrap();
        let payload = prepared_svg(&page, &fragment).unwrap().unwrap();
        assert_eq!(
            (payload.viewport.width, payload.viewport.height),
            (width, height)
        );
    }
}

#[test]
fn inline_svg_attribute_height_paginates_with_one_original_viewport() {
    let document = dom(
        "<style>@page {size:200px 100px;margin:10px} body {margin:0} svg {display:block}</style><svg width='40' height='180'><rect width='40' height='180'/></svg>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    assert_eq!(layout.pages().count(), 3);
    for (index, page) in layout.pages().enumerate() {
        let fragment = page
            .fragments()
            .find(|f| page.dom().local_name(f.node()) == Some("svg"))
            .unwrap();
        let viewport = prepared_svg(&page, &fragment).unwrap().unwrap().viewport;
        assert_eq!(
            (viewport.x, viewport.y, viewport.width, viewport.height),
            (10.0, 10.0 - 80.0 * index as f32, 40.0, 180.0)
        );
    }
}

#[test]
fn inline_svg_split_across_pages_is_prepared_once() {
    let document = dom(
        "<style>@page {size:200px 100px;margin:10px} body {margin:0} svg {display:block}</style><svg width='40' height='180'><rect width='40' height='180' fill='red'/></svg>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    assert_eq!(layout.pages().count(), 3);
    let mut sources = Vec::new();
    for (index, page) in layout.pages().enumerate() {
        let fragment = page
            .fragments()
            .find(|f| page.dom().local_name(f.node()) == Some("svg"))
            .unwrap();
        let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
        assert_eq!(svg.viewport.y, 10.0 - 80.0 * index as f32);
        sources.push(svg.source);
    }
    assert!(sources.iter().all(|source| *source == sources[0]));
    assert_eq!(
        layout
            .caches
            .iter()
            .map(|caches| caches.svg_sources.len())
            .sum::<usize>(),
        1
    );
}

#[test]
fn inline_svg_in_a_running_element_is_prepared_once() {
    let document = dom(
        "<style>@page {size:200px 100px;margin:30px 10px;@top-left{content:element(hdr)}} body {margin:0} .hdr {position:running(hdr)} p {break-after:page}</style><div class='hdr'><svg width='20' height='10'><rect width='20' height='10' fill='red'/></svg></div><p>a</p><p>b</p><p>c</p>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    assert!(layout.pages().count() >= 3);
    let mut sources = Vec::new();
    let mut running = None;
    for page in layout.pages() {
        let margin_box = page.margin_boxes().into_iter().next().unwrap();
        let placed = page
            .margin_box_running_element(&margin_box)
            .unwrap()
            .unwrap();
        let element = placed.layout.page();
        let fragment = element
            .fragments()
            .find(|f| element.dom().local_name(f.node()) == Some("svg"))
            .unwrap();
        sources.push(prepared_svg(&element, &fragment).unwrap().unwrap().source);
        running = Some(placed.layout);
    }
    assert!(sources.iter().all(|source| *source == sources[0]));
    assert_eq!(running.unwrap().svg_sources.len(), 1);
}

#[test]
fn the_faces_of_svg_text_belong_to_the_whole_layout() {
    // The first page has a wide left margin, so the later pages are wider and
    // are laid out again in a continuation, and the header is a running
    // element.
    let words = (0..60)
        .map(|index| format!("w{index:03}"))
        .collect::<Vec<_>>()
        .join(" ");
    let document = dom(&format!(
        "<style>@page {{size:300px 100px;margin:30px 10px;@top-left{{content:element(hdr)}}}} @page :first {{margin-left:120px}} body {{margin:0}} .hdr {{position:running(hdr)}}</style><div class='hdr'><svg width='20' height='10'><text>A</text></svg></div><p>{words}</p>"
    ));
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    assert!(layout.caches.len() >= 2, "a continuation was laid out");
    let faces = layout.running_layouts.shared().faces();
    for caches in &layout.caches {
        assert!(std::sync::Arc::ptr_eq(caches.svg_sources.faces(), faces));
    }
    let page = layout.pages().last().unwrap();
    let margin_box = page.margin_boxes().into_iter().next().unwrap();
    let placed = page
        .margin_box_running_element(&margin_box)
        .unwrap()
        .unwrap();
    assert!(std::sync::Arc::ptr_eq(
        placed.layout.svg_sources.faces(),
        faces
    ));
    // A layout made for a consumer that outlives the document layout.
    let mut owned = super::page::OwnedRunningLayouts::default();
    let placed = page
        .owned_margin_box_running_element(&margin_box, &mut owned)
        .unwrap()
        .unwrap();
    assert!(std::sync::Arc::ptr_eq(
        owned.layouts[placed.layout].svg_sources.faces(),
        faces
    ));
}

#[test]
fn the_svg_rasters_of_a_layout_draw_from_one_budget() {
    let document = dom(
        "<style>@page {size:200px 100px;margin:30px 10px;@top-left{content:element(hdr)}} body {margin:0} .hdr {position:running(hdr)} p {break-after:page}</style><div class='hdr'><svg width='20' height='10'><mask id='m'><rect width='10' height='10' fill='white'/></mask><rect width='20' height='10' fill='red' mask='url(#m)'/></svg></div><p>a</p><p>b</p><p>c</p>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let shared = layout.running_layouts.shared();
    for caches in &layout.caches {
        assert!(std::ptr::eq(
            caches.svg_sources.shared().work(),
            shared.work()
        ));
    }
    let left = || shared.work().left();
    let draw = |layout: &RunningElementLayout| {
        let element = layout.page();
        let fragment = element
            .fragments()
            .find(|f| element.dom().local_name(f.node()) == Some("svg"))
            .unwrap();
        let svg = element.inline_svg(&fragment).unwrap().unwrap();
        assert!(matches!(svg.content, ImageContent::Raster(_)));
    };
    let before = left();
    let mut spent = None;
    assert!(layout.pages().count() >= 3);
    for page in layout.pages() {
        let margin_box = page.margin_boxes().into_iter().next().unwrap();
        let placed = page
            .margin_box_running_element(&margin_box)
            .unwrap()
            .unwrap();
        draw(placed.layout);
        // The picture is drawn once and kept for the other pages.
        let after = left();
        assert!(after < before);
        assert_eq!(*spent.get_or_insert(after), after);
    }
    // A layout made apart from the document layout keeps a cache of its own,
    // but its pictures take their work from the same budget.
    let page = layout.pages().next().unwrap();
    let margin_box = page.margin_boxes().into_iter().next().unwrap();
    let mut owned = super::page::OwnedRunningLayouts::default();
    let placed = page
        .owned_margin_box_running_element(&margin_box, &mut owned)
        .unwrap()
        .unwrap();
    draw(&owned.layouts[placed.layout]);
    assert!(left() < spent.unwrap());
}

#[test]
fn inline_svg_payload_uses_the_resolved_content_box_and_host_style() {
    let document = dom(
        "<style>@page {size:300px 200px;margin:10px} body {margin:0} svg {box-sizing:border-box;width:200px;height:120px;border:2px solid black;padding:10%;color:blue;opacity:.5}</style><svg xmlns='http://www.w3.org/2000/svg' width='200' height='120' style='display:block'><rect width='10' height='10' fill='currentColor' opacity='inherit'/></svg>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let page = layout.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    let content = fragment.content_rect().unwrap();
    // `padding: 10%` is 28px on every side: percentages refer to the page
    // area's 280px width, also for the top and bottom.
    assert_eq!(
        (content.x, content.y, content.width, content.height),
        (40.0, 40.0, 140.0, 60.0)
    );
    let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
    assert_eq!(svg.viewport, content);
    assert_eq!(svg.host_opacity, Some(0.5));
    let prepared = raikiri_svg::SvgDocument::parse(svg.source.as_bytes()).unwrap();
    assert_eq!(prepared.intrinsic_size().width, Some(140.0));
    assert_eq!(prepared.intrinsic_size().height, Some(60.0));
    let image = prepared
        .rasterize(
            raikiri_svg::SvgViewport {
                width: content.width,
                height: content.height,
            },
            raikiri_svg::SvgRootStyle::default(),
            None,
        )
        .unwrap();
    let offset = (2 * image.width as usize + 2) * 4;
    assert_eq!(&image.rgba[offset..offset + 4], &[0, 0, 255, 64]);
}

#[test]
fn inline_svg_payload_does_not_fold_parent_opacity_into_the_svg_source() {
    let document = dom(
        "<style>@page {size:200px 100px;margin:0} body {margin:0} div {opacity:.4} svg {display:block;opacity:.5}</style><div><svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'><rect width='20' height='10' fill='red'/></svg></div>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let page = layout.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
    assert_eq!(svg.host_opacity, Some(0.5));
    let alphas: Vec<_> = page
        .paint_order()
        .into_iter()
        .filter_map(|event| match event {
            PaintEvent::PushOpacity(alpha) => Some(alpha),
            _ => None,
        })
        .collect();
    assert_eq!(alphas, [0.4, 0.5]);
}

/// The first page of `html` laid out with `options`, run through `check`.
fn with_first_page(html: &str, options: LayoutOptions<'_, '_>, check: impl FnOnce(&Page<'_>)) {
    let document = dom(html);
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            options,
        )
        .unwrap(),
    );
    check(&layout.page(0).unwrap());
}

/// The picture of the first inline SVG of `page`.
fn svg_picture(page: &Page<'_>) -> Result<Option<InlineSvg>, raikiri_svg::SvgSceneError> {
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    page.inline_svg(&fragment)
}

const SVG_PAGE: &str = "<style>@page {size:200px 100px;margin:0} body {margin:0} svg {display:block;opacity:.5}</style>";

#[test]
fn inline_svg_is_a_scene_unless_the_root_asks_for_pixels() {
    let html = format!(
        "{SVG_PAGE}<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'><rect width='20' height='10' fill='red'/></svg>"
    );
    with_first_page(&html, LayoutOptions::new(), |page| {
        let svg = svg_picture(page).unwrap().unwrap();
        let ImageContent::Vector(scene) = svg.content else {
            panic!("a scene is the default");
        };
        assert_eq!(scene.size, (20.0, 10.0));
        assert_eq!(svg.host_opacity, Some(0.5));
        assert_eq!((svg.viewport.width, svg.viewport.height), (20.0, 10.0));
    });
    let options = || LayoutOptions::new().svg_raster_scale(2.0);
    let rastered = html.replace("<svg ", "<svg style='--raikiri-svg-rendering: raster' ");
    with_first_page(&rastered, options(), |page| {
        let ImageContent::Raster(pixels) = svg_picture(page).unwrap().unwrap().content else {
            panic!("the root asks for pixels");
        };
        assert_eq!((pixels.width, pixels.height), (40, 20));
    });
    // The default of the layout is the rendering of every root that names none.
    with_first_page(
        &html,
        options().svg_rendering(SvgRendering::Raster),
        |page| {
            assert!(matches!(
                svg_picture(page).unwrap().unwrap().content,
                ImageContent::Raster(_)
            ));
        },
    );
}

#[test]
fn inline_svg_reports_a_picture_that_cannot_be_drawn_each_time_it_is_asked_for() {
    // Forty filter results of a viewport drawn a hundred times over ask for
    // more pixels than a filter may hold.
    let html = format!(
        "{SVG_PAGE}<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><filter id='f'>{}</filter><rect width='40' height='20' filter='url(#f)'/></svg>",
        "<feOffset dx='1'/>".repeat(40)
    );
    with_first_page(
        &html,
        LayoutOptions::new().svg_raster_scale(100.0),
        |page| {
            for _ in 0..2 {
                assert!(matches!(
                    svg_picture(page),
                    Err(raikiri_svg::SvgSceneError::Svg(
                        raikiri_svg::SvgError::FilterLimitExceeded { .. }
                    ))
                ));
            }
        },
    );
}

#[test]
fn inline_svg_falls_back_to_pixels_for_a_mask_and_reports_an_invalid_document() {
    let masked = format!(
        "{SVG_PAGE}<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'><mask id='m'><rect width='10' height='10' fill='white'/></mask><rect width='20' height='10' fill='red' mask='url(#m)'/></svg>"
    );
    with_first_page(&masked, LayoutOptions::new(), |page| {
        let ImageContent::Raster(pixels) = svg_picture(page).unwrap().unwrap().content else {
            panic!("a mask is drawn as pixels");
        };
        assert_eq!((pixels.width, pixels.height), (20, 10));
    });
    // A document that is not valid has no picture in either rendering, and
    // the error says why.
    let broken = format!(
        "{SVG_PAGE}<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'><use href='#missing'/><image href='https://example.invalid/a.png' width='4' height='4'/></svg>"
    );
    with_first_page(&broken, LayoutOptions::new(), |page| {
        assert!(matches!(
            svg_picture(page),
            Err(raikiri_svg::SvgSceneError::Svg(_))
        ));
    });
}

#[test]
fn inline_svg_with_a_filter_is_pixels_that_carry_the_blur() {
    // One filtered SVG used to fail the picture, and with it the render.
    let html = "<style>@page{size:200px 100px;margin:0}body{margin:0}</style>\
        <svg width='100' height='60'><filter id='f'><feGaussianBlur stdDeviation='3'/></filter>\
        <rect x='10' y='10' width='60' height='30' fill='red' filter='url(#f)'/></svg>";
    with_first_page(html, LayoutOptions::new(), |page| {
        let ImageContent::Raster(pixels) = svg_picture(page).unwrap().unwrap().content else {
            panic!("a filter is drawn as pixels");
        };
        assert_eq!((pixels.width, pixels.height), (100, 60));
        let alpha = |x: usize, y: usize| pixels.rgba[(y * 100 + x) * 4 + 3];
        // The rectangle is 60 by 30 pixels; the blur adds a soft rim to it.
        let shown = pixels.rgba.chunks_exact(4).filter(|p| p[3] > 0).count();
        assert!(shown > 60 * 30 + 400, "{shown} visible pixels");
        assert_eq!(alpha(40, 25), 255);
        assert!(alpha(10, 25) > 0 && alpha(10, 25) < 255);
    });
}

#[test]
fn inline_svg_split_across_pages_is_built_once() {
    let document = dom(
        "<style>@page {size:200px 100px;margin:10px} body {margin:0} svg {display:block}</style><svg width='40' height='180'><rect width='40' height='180' fill='red'/></svg>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    assert_eq!(layout.pages().count(), 3);
    let scenes: Vec<_> = layout
        .pages()
        .map(|page| match svg_picture(&page).unwrap().unwrap().content {
            ImageContent::Vector(scene) => scene,
            ImageContent::Raster(_) => panic!("a scene is the default"),
        })
        .collect();
    assert!(
        scenes
            .iter()
            .all(|scene| std::sync::Arc::ptr_eq(scene, &scenes[0]))
    );
    let kept: usize = layout
        .caches
        .iter()
        .map(|caches| caches.svg_sources.kept_pictures())
        .sum();
    assert_eq!(kept, 1);
}

#[test]
fn inline_svgs_with_the_same_markup_share_one_picture() {
    let icon = "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'><rect width='20' height='10' fill='red'/></svg>";
    let other = icon.replace("red", "blue");
    let html = format!("{SVG_PAGE}{icon}{icon}{other}{icon}");
    with_first_page(&html, LayoutOptions::new(), |page| {
        let scenes: Vec<_> = page
            .fragments()
            .filter(|f| page.dom().local_name(f.node()) == Some("svg"))
            .map(
                |fragment| match page.inline_svg(&fragment).unwrap().unwrap().content {
                    ImageContent::Vector(scene) => scene,
                    ImageContent::Raster(_) => panic!("a scene is the default"),
                },
            )
            .collect();
        assert_eq!(scenes.len(), 4);
        for same in [&scenes[1], &scenes[3]] {
            assert!(std::sync::Arc::ptr_eq(&scenes[0], same));
        }
        assert!(!std::sync::Arc::ptr_eq(&scenes[0], &scenes[2]));
        // Each root has its prepared source, and the two pictures are kept.
        assert_eq!(page.svg_sources.len(), 4);
        assert_eq!(page.svg_sources.kept_pictures(), 2);
    });
}

#[test]
fn ordinary_boxes_have_content_geometry_and_no_inline_svg_payload() {
    let document = dom(
        "<style>@page {size:200px 100px;margin:0} body {margin:0} div {width:100px;height:50px;padding:5px;border:2px solid black}</style><div></div>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let page = layout.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("div"))
        .unwrap();
    let content = fragment.content_rect().unwrap();
    assert_eq!(
        (content.x, content.y, content.width, content.height),
        (7.0, 7.0, 100.0, 50.0)
    );
    assert!(page.inline_svg(&fragment).unwrap().is_none());
}

#[test]
fn layout_exposes_the_cascade_used_for_layout_and_page_styles() {
    let doc = dom(PAGED);
    let layout = completed(
        layout(
            &doc,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .expect("layout"),
    );
    let page = layout.page(0).expect("page 0");
    let p = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("p"))
        .expect("a <p> fragment");
    assert!(page.computed(p.node()).is_some());
    assert!(page.computed(NodeId(1_000_000)).is_none());
    let _ = page.page_style().declarations();
    assert!(layout.page(layout.page_count()).is_none());
}

#[test]
fn layout_aborts_before_layout_without_partial_result() {
    let doc = dom(PAGED);
    let controller = AbortController::new();
    controller.abort();
    let config = LayoutConfig::builder()
        .signal(Some(controller.signal.clone()))
        .build();
    let status = layout(&doc, PageDefaults::default(), config, LayoutOptions::new()).expect("ok");
    assert!(matches!(status, LayoutStatus::Aborted));
}

#[derive(Default)]
struct CountProperties(usize);
impl ConsumerPropertyObserver for CountProperties {
    fn observe_event(&mut self, _: ConsumerPropertyEvent) -> std::io::Result<()> {
        self.0 += 1;
        Ok(())
    }
}

struct FailProperties;
impl ConsumerPropertyObserver for FailProperties {
    fn observe_event(&mut self, _: ConsumerPropertyEvent) -> std::io::Result<()> {
        Err(std::io::Error::other("consumer failed"))
    }
}

#[test]
fn layout_delivers_consumer_properties_before_returning() {
    let doc = dom("<h1 style='bookmark-level: 1'>x</h1>");
    let registrations = [crate::ConsumerPropertyRegistration::integer(
        "bookmark-level",
    )];
    let mut observer = CountProperties::default();
    let status = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().consumer_properties(&registrations, &mut observer),
    )
    .expect("layout");
    assert!(matches!(status, LayoutStatus::Completed(_)));
    assert_eq!(observer.0, 1);
}

#[derive(Default)]
struct CollectProperties(Vec<raikiri_traits::ConsumerPropertyValue>);
impl ConsumerPropertyObserver for CollectProperties {
    fn observe_event(&mut self, event: ConsumerPropertyEvent) -> std::io::Result<()> {
        self.0.push(event.value);
        Ok(())
    }
}

#[test]
fn keyword_consumer_properties_report_the_registered_spelling() {
    let doc = dom("<style>:root { --state: Closed; --bad: ajar } \
         .ignored { bookmark-state: open; bookmark-state: ajar }</style>\
         <h1 style='bookmark-state: OPEN'>a</h1>\
         <h2 style='bookmark-state: var(--state)'>b</h2>\
         <h3 style='bookmark-state: var(--bad)'>c</h3>\
         <h4 class='ignored'>d</h4>");
    let registrations = [crate::ConsumerPropertyRegistration::keyword(
        "bookmark-state",
        &["open", "closed"],
    )];
    let mut observer = CollectProperties::default();
    layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().consumer_properties(&registrations, &mut observer),
    )
    .expect("layout");
    let keyword = |value: &str| raikiri_traits::ConsumerPropertyValue::Keyword(value.into());
    assert_eq!(
        observer.0,
        [keyword("open"), keyword("closed"), keyword("open")]
    );
}

#[test]
fn text_consumer_properties_resolve_counters_and_named_strings() {
    let doc = dom("<style>body { counter-reset: chapter } \
         h1 { counter-increment: chapter; counter-reset: section; string-set: title content(); \
              bookmark-label: counter(chapter, upper-roman) \". \" content() } \
         h2 { counter-increment: section; \
              bookmark-label: counters(chapter, \"/\") \"-\" counter(section) string(missing, last) \" of \" string(title) } \
         .hidden { display: none; string-set: title \"Hidden\" } \
         .contents { display: contents; string-set: title \"Contents\" } \
         .quote { bookmark-label: open-quote }</style>\
         <h1>Intro</h1><h2>A</h2><h1>Next\u{000C}Page</h1><div class=hidden>x</div><div class=contents><h2>B</h2></div><p class=quote>q</p>");
    let registrations = [crate::ConsumerPropertyRegistration::text("bookmark-label")];
    let mut observer = CollectProperties::default();
    layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().consumer_properties(&registrations, &mut observer),
    )
    .expect("layout");
    let text = |value: &str| raikiri_traits::ConsumerPropertyValue::Text(value.into());
    assert_eq!(
        observer.0,
        [
            text("I. Intro"),
            text("1-1 of Intro"),
            text("II. Next Page"),
            text("2-1 of Next\u{000C}Page"),
        ]
    );
}

#[test]
fn text_consumer_values_stop_at_the_text_limit() {
    // Repeated items would copy the element's text once each.
    let long = "word ".repeat(2000);
    let repeat = |item: &str| vec![item; 50].join(" ");
    let doc = dom(&format!(
        "<style>h1 {{ string-set: title {} }} \
         h1 {{ bookmark-label: {} }} h2 {{ bookmark-label: {} }}</style>\
         <h1>{long}</h1><h2>x</h2>",
        repeat("content()"),
        repeat("content(text)"),
        repeat("string(title)"),
    ));
    let registrations = [crate::ConsumerPropertyRegistration::text("bookmark-label")];
    let mut observer = CollectProperties::default();
    layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().consumer_properties(&registrations, &mut observer),
    )
    .expect("layout");
    let limit = raikiri_dom::MAX_GENERATED_TEXT_BYTES;
    assert_eq!(observer.0.len(), 2);
    for value in &observer.0 {
        let raikiri_traits::ConsumerPropertyValue::Text(text) = value else {
            panic!("{value:?}");
        };
        assert_eq!(text.len(), limit);
        assert!(text.starts_with("word word"));
    }
}

#[test]
fn text_after_a_full_named_string_is_left_out_of_a_consumer_value() {
    // The heading's dash does not fit, so the named string is full: the
    // literal after `string()` must not fill the room.
    let long = "a".repeat(raikiri_dom::MAX_GENERATED_TEXT_BYTES - 1);
    let doc = dom(&format!(
        "<style>h1 {{ string-set: title content() }} \
         h2 {{ bookmark-label: string(title) \"1\" }}</style>\
         <h1>{long}&#x2014;</h1><h2>x</h2>"
    ));
    let registrations = [crate::ConsumerPropertyRegistration::text("bookmark-label")];
    let mut observer = CollectProperties::default();
    layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().consumer_properties(&registrations, &mut observer),
    )
    .expect("layout");
    assert_eq!(
        observer.0,
        [raikiri_traits::ConsumerPropertyValue::Text(long)]
    );
}

#[test]
fn layout_returns_observer_errors() {
    let doc = dom("<h1 style='bookmark-level: 1'>x</h1>");
    let registrations = [crate::ConsumerPropertyRegistration::integer(
        "bookmark-level",
    )];
    let mut observer = FailProperties;
    let err = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().consumer_properties(&registrations, &mut observer),
    )
    .err()
    .expect("observer error");
    assert!(matches!(err, RenderError::Observer(_)));
}

#[test]
fn layout_keeps_the_input_document_usable() {
    let doc = dom(PAGED);
    let first = completed(
        layout(
            &doc,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .expect("layout"),
    );
    let second = completed(
        layout(
            &doc,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .expect("layout"),
    );
    assert_eq!(first.page_count(), second.page_count());
}

const NAV: &str = "<style>@page { size: 300px 200px; margin: 20px } p { margin: 0; height: 120px }</style>\
    <p id='first'>one <a href=' #second '>jump</a> <a href='#x'>a</a><a href='#x'>b</a></p>\
    <p id='second' style='break-before: page'>two</p><a name='named'>n</a><p id='first'>dup</p>\
    <div style='display:none' id='hidden'>h</div><a href='   '>empty</a>";

fn laid_out(html: &str) -> DocumentLayout {
    completed(
        layout(
            &dom(html),
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .expect("layout"),
    )
}

/// Pagination grows the body around a table split across pages. The root,
/// a formatting context of its own, still holds the 16px margin of the
/// body's last box, which collapses through the end of the body and is
/// larger than the body's own 8px.
#[test]
fn the_root_keeps_the_last_margin_of_the_body_below_a_split_table() {
    let rows: String = (0..60).map(|row| format!("<tr><td>{row}</tr>")).collect();
    let layout = laid_out(&format!(
        "<style>body {{ margin: 8px }} p {{ margin: 16px 0 }}</style>\
         <table>{rows}</table><p>end</p>"
    ));
    assert!(layout.page_count() > 1, "the table spans pages");
    let page = layout.page(layout.page_count() - 1).expect("last page");
    let p = find(&page.dom(), page.dom().root(), "p").expect("p");
    let p = page
        .fragments()
        .find(|fragment| fragment.node() == p)
        .expect("the paragraph is on the last page")
        .rect();
    let root = page.root_box().expect("root box").border_box;
    assert_eq!(root.y + root.height - (p.y + p.height), 16.0);
}

/// A table on a named page with other margins starts after the first page
/// and is laid out at its own width, under page numbers of its own. The
/// header that repeats on each of its pages has a fragment on each.
#[test]
fn a_repeated_table_header_has_a_fragment_on_each_page_of_a_named_page_run() {
    let before: String = (0..80).map(|_| "<p>before</p>").collect();
    let rows: String = (0..120).map(|row| format!("<tr><td>{row}</tr>")).collect();
    let layout = laid_out(&format!(
        "<style>@page wide {{ margin: .3in }} table {{ page: wide }}</style>\
         {before}<table><thead><tr><th>head</tr></thead><tbody>{rows}</tbody></table>"
    ));
    let mut pages_of_the_table = 0;
    for index in 0..layout.page_count() {
        let page = layout.page(index).expect("page");
        let dom = page.dom();
        let body = find(&dom, dom.root(), "tbody").expect("tbody");
        if !page.fragments().any(|fragment| fragment.node() == body) {
            continue;
        }
        pages_of_the_table += 1;
        let head = find(&dom, dom.root(), "thead").expect("thead");
        assert!(
            page.fragments().any(|fragment| fragment.node() == head),
            "page {index} has no fragment of the header"
        );
    }
    assert!(pages_of_the_table > 2, "the table spans pages");
}

#[test]
fn anchors_index_ids_and_a_names_first_in_document_order() {
    let layout = laid_out(NAV);
    let anchors = layout.anchors();
    let first = anchors.get("first").expect("first");
    assert_eq!(first.page_index, 0);
    let second = anchors.get("second").expect("second");
    assert!(
        second.page_index >= 1,
        "second paragraph is on a later page"
    );
    assert!(anchors.get("named").is_some());
    assert!(
        anchors.get("hidden").is_none(),
        "display:none has no fragment"
    );
}

#[test]
fn links_group_quads_by_owner_and_target_and_trim_href() {
    let layout = laid_out(NAV);
    let page0 = layout.page(0).expect("page 0");
    let links: Vec<_> = page0.links().collect();
    let jump = links
        .iter()
        .find(|l| l.target == "#second")
        .expect("trimmed href");
    assert!(!jump.quads.is_empty());
    let xs: Vec<_> = links.iter().filter(|l| l.target == "#x").collect();
    assert_eq!(
        xs.len(),
        2,
        "two <a> owners with the same target stay separate"
    );
    assert!(
        links.iter().all(|l| !l.target.is_empty()),
        "blank href makes no link"
    );
}

#[test]
fn is_rendered_reflects_fragments_and_is_total() {
    let layout = laid_out(NAV);
    let page = layout.page(0).expect("page 0");
    let p = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("p"))
        .expect("p");
    assert!(layout.is_rendered(p.node()));
    assert!(!layout.is_rendered(NodeId(1_000_000)));
}

#[test]
fn dom_and_computed_reject_large_node_ids() {
    let result = laid_out(PAGED);
    let page = result.page(0).expect("page");
    let view = page.dom();
    for bad in [NodeId(1_u64 << 32), NodeId(u64::MAX)] {
        assert_eq!(view.kind(bad), None);
        assert_eq!(view.parent(bad), None);
        assert_eq!(view.children(bad).count(), 0);
        assert_eq!(view.local_name(bad), None);
        assert_eq!(view.namespace(bad), None);
        assert_eq!(view.attr(bad, "id"), None);
        assert_eq!(view.text(bad), None);
        assert_eq!(view.text_content(bad), "");
        assert!(page.computed(bad).is_none());
        assert!(!result.is_rendered(bad));
    }
}

// Losing the abort check after consumer delivery would return a partial result.
#[test]
fn layout_aborts_when_property_observer_aborts() {
    let doc = dom("<h1 style='bookmark-level:1'>x</h1>");
    let registrations = [crate::ConsumerPropertyRegistration::integer(
        "bookmark-level",
    )];
    let controller = AbortController::new();
    let mut count = 0;
    let mut observer = |_: ConsumerPropertyEvent| {
        count += 1;
        controller.abort();
        Ok::<_, std::io::Error>(())
    };
    let status = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::builder()
            .signal(Some(controller.signal.clone()))
            .build(),
        LayoutOptions::new().consumer_properties(&registrations, &mut observer),
    )
    .unwrap();
    assert!(matches!(status, LayoutStatus::Aborted));
    assert_eq!(count, 1);
    assert!(matches!(
        layout(
            &doc,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new()
        )
        .unwrap(),
        LayoutStatus::Completed(_)
    ));
}

// An abort fired by the observer does not stop the current batch: the driver
// still delivers the remaining events before reporting Aborted with no partial
// result. The consumer discards the per-call collection in that case.
#[test]
fn layout_abort_on_first_event_still_delivers_remaining_batch() {
    let doc = dom("<h1 style='bookmark-level: 1'>a</h1>\
         <h2 style='bookmark-level: 2'>b</h2><p style='bookmark-level: 3'>c</p>");
    let registrations = [crate::ConsumerPropertyRegistration::integer(
        "bookmark-level",
    )];
    let controller = AbortController::new();
    let mut values = Vec::new();
    let mut orders = Vec::new();
    let mut observer = |event: ConsumerPropertyEvent| {
        if let raikiri_traits::ConsumerPropertyValue::Integer(value) = event.value {
            values.push(value);
        }
        orders.push(event.source_order);
        controller.abort();
        Ok::<_, std::io::Error>(())
    };
    let status = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::builder()
            .signal(Some(controller.signal.clone()))
            .build(),
        LayoutOptions::new().consumer_properties(&registrations, &mut observer),
    )
    .expect("layout returns a status, not an observer error");
    assert!(
        matches!(status, LayoutStatus::Aborted),
        "abort during delivery reports Aborted"
    );
    assert_eq!(
        values,
        vec![1, 2, 3],
        "full batch is delivered in document order"
    );
    assert_eq!(orders.len(), 3);
    assert!(
        orders.windows(2).all(|pair| pair[0] < pair[1]),
        "source order is strictly increasing, got {orders:?}"
    );
}

// Aborting on a middle event delivers the same full batch, not a prefix.
#[test]
fn layout_abort_on_middle_event_delivers_full_batch_without_partial_result() {
    let doc = dom("<h1 style='bookmark-level: 1'>a</h1>\
         <h2 style='bookmark-level: 2'>b</h2><p style='bookmark-level: 3'>c</p>");
    let registrations = [crate::ConsumerPropertyRegistration::integer(
        "bookmark-level",
    )];
    let controller = AbortController::new();
    let mut values = Vec::new();
    let mut seen = 0;
    let mut observer = |event: ConsumerPropertyEvent| {
        seen += 1;
        if let raikiri_traits::ConsumerPropertyValue::Integer(value) = event.value {
            values.push(value);
        }
        if seen == 2 {
            controller.abort();
        }
        Ok::<_, std::io::Error>(())
    };
    let status = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::builder()
            .signal(Some(controller.signal.clone()))
            .build(),
        LayoutOptions::new().consumer_properties(&registrations, &mut observer),
    )
    .expect("layout returns a status, not an observer error");
    assert!(matches!(status, LayoutStatus::Aborted));
    assert_eq!(
        values,
        vec![1, 2, 3],
        "events after the aborting event are still delivered"
    );
}

// A second origin offset would move placements and clickable areas off the page.
#[test]
fn layout_page_origin_is_applied_once_to_fragments_and_links() {
    let doc = dom(
        "<style>body{margin:0} @page{size:100px 100px;margin:20px;padding:5px} div{width:10px;height:10px}</style><div><a href=' /go '>x</a></div>",
    );
    let result = completed(
        layout(
            &doc,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let page = result.page(0).unwrap();
    let rect = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("div"))
        .unwrap()
        .rect();
    assert_eq!(rect, raikiri_traits::PaintRect::new(25.0, 25.0, 10.0, 10.0));
    assert_eq!(
        page.geometry().content_box,
        raikiri_traits::PaintRect::new(25.0, 25.0, 50.0, 50.0)
    );
    let text = page
        .fragments()
        .find(|f| f.kind() == FragmentKind::Text)
        .unwrap()
        .rect();
    let links: Vec<_> = page.links().collect();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].target, "/go");
    assert_eq!(links[0].quads, &[text]);
}

fn transformed_link_page(transform: &str) -> DocumentLayout {
    laid_out(&format!(
        "<style>@page{{size:200px 200px;margin:0}} body{{margin:0}} \
         div{{width:20px;height:20px;transform:{transform}}} \
         a{{display:block;width:20px;height:10px}}</style>\
         <div id=t><a href=/go></a></div>"
    ))
}

fn assert_quad_near(actual: [(f32, f32); 4], expected: [(f32, f32); 4]) {
    for (actual, expected) in actual.iter().zip(expected) {
        assert!(
            (actual.0 - expected.0).abs() < 1e-3 && (actual.1 - expected.1).abs() < 1e-3,
            "{actual:?} != {expected:?}"
        );
    }
}

// spec: https://www.w3.org/TR/css-transforms-1/#transform-rendering
// A transform moves the clickable area with the painted box.
#[test]
fn link_paint_quads_follow_a_translation() {
    let layout = transformed_link_page("translate(10px,5px)");
    let page = layout.page(0).unwrap();
    let links: Vec<_> = page.links().collect();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].quads, &[PaintRect::new(0.0, 0.0, 20.0, 10.0)]);
    assert_eq!(links[0].paint_quads.len(), 1);
    assert_quad_near(
        links[0].paint_quads[0],
        [(10.0, 5.0), (30.0, 5.0), (30.0, 15.0), (10.0, 15.0)],
    );
    let div = find(&page.dom(), page.dom().root(), "div").unwrap();
    assert_eq!(
        page.paint_transform(div),
        Some(PaintTransform::translate(10.0, 5.0))
    );
    assert_eq!(
        layout.anchors().get("t").map(|anchor| anchor.point),
        Some((10.0, 5.0))
    );
}

// spec: https://www.w3.org/TR/css-transforms-1/#transform-rendering
// The transform of the root element moves the whole page, the clickable
// areas and the anchors with it. They are reported inside it, as the paint
// events are, and the caller moves them by the root box's transform.
#[test]
fn link_areas_and_anchors_are_reported_inside_the_root_transform() {
    let layout = laid_out(
        "<style>@page{size:200px 200px;margin:0} body{margin:0} \
         html{transform:translate(30px,10px)} \
         a{display:block;width:20px;height:10px}</style>\
         <p id=t>text</p><a href=/go></a>",
    );
    let page = layout.page(0).unwrap();
    let links: Vec<_> = page.links().collect();
    assert_eq!(links.len(), 1);
    let area = links[0].quads[0];
    assert_eq!(links[0].paint_quads.len(), 1);
    assert_quad_near(
        links[0].paint_quads[0],
        [
            (area.x, area.y),
            (area.x + area.width, area.y),
            (area.x + area.width, area.y + area.height),
            (area.x, area.y + area.height),
        ],
    );
    let anchor = layout.anchors().get("t").expect("anchor").point;
    let p = find(&page.dom(), page.dom().root(), "p").unwrap();
    assert_eq!(page.paint_transform(p), Some(PaintTransform::IDENTITY));
    let root = page.root_box().expect("root box");
    let transform = root.transform.expect("root transform");
    assert_eq!(transform.apply(anchor), (anchor.0 + 30.0, anchor.1 + 10.0));
    assert_eq!(
        transform.apply((area.x, area.y)),
        (area.x + 30.0, area.y + 10.0)
    );
}

// spec: https://www.w3.org/TR/css-transforms-1/#transform-rendering
// On a later page, a link inside a transformed box is reported with that
// box's transform and inside the root's, like its paint events; the root's
// transform then moves both it and the anchor of the box with the page.
#[test]
fn link_areas_and_anchors_on_a_later_page_nest_inside_the_root_transform() {
    let layout = laid_out(
        "<style>@page{size:200px 100px;margin:0} body{margin:0} \
         html{transform:translate(30px,10px)} .s{height:150px} \
         .t{transform:translate(7px,3px)} a{display:block;width:20px;height:10px}</style>\
         <div class=s></div><div class=t id=t><a href=/go></a></div>",
    );
    assert_eq!(layout.page(0).unwrap().links().count(), 0);
    let page = layout.page(1).unwrap();
    let links: Vec<_> = page.links().collect();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].quads, &[PaintRect::new(0.0, 50.0, 20.0, 10.0)]);
    let inside = [(7.0, 53.0), (27.0, 53.0), (27.0, 63.0), (7.0, 63.0)];
    assert_quad_near(links[0].paint_quads[0], inside);
    let anchor = layout.anchors().get("t").expect("anchor");
    assert_eq!((anchor.page_index, anchor.point), (1, (7.0, 53.0)));
    // Every page carries the same root transform, which the caller applies.
    for index in 0..layout.page_count() {
        let root = layout.page(index).unwrap().root_box().expect("root box");
        assert_eq!(root.transform, Some(PaintTransform::translate(30.0, 10.0)));
    }
    let root = page.root_box().unwrap().transform.unwrap();
    assert_eq!(root.apply(anchor.point), (37.0, 63.0));
    assert_quad_near(
        links[0].paint_quads[0].map(|point| root.apply(point)),
        [(37.0, 63.0), (57.0, 63.0), (57.0, 73.0), (37.0, 73.0)],
    );
}

// A mixed calc() resolves its percentage against the transformed box.
#[test]
fn a_paint_transform_resolves_a_mixed_calc_translation() {
    // `scale(1)` takes the general transform path.
    let layout = transformed_link_page("scale(1) translate(calc(50% + 1px), calc(-100% - 2px))");
    let page = layout.page(0).unwrap();
    let div = find(&page.dom(), page.dom().root(), "div").unwrap();
    assert_eq!(
        page.paint_transform(div),
        Some(PaintTransform::translate(11.0, -22.0))
    );
}

// Text takes the transform of the element it is in.
#[test]
fn link_paint_quads_of_text_follow_the_enclosing_transform() {
    let layout = laid_out(
        "<style>@page{size:200px 200px;margin:0} body{margin:0} \
         div{transform:translate(7px,3px)}</style><div><a href=/go>x</a></div>",
    );
    let page = layout.page(0).unwrap();
    let links: Vec<_> = page.links().collect();
    let quad = links[0].quads[0];
    assert_quad_near(
        links[0].paint_quads[0],
        [
            (quad.x + 7.0, quad.y + 3.0),
            (quad.x + quad.width + 7.0, quad.y + 3.0),
            (quad.x + quad.width + 7.0, quad.y + quad.height + 3.0),
            (quad.x + 7.0, quad.y + quad.height + 3.0),
        ],
    );
}

// Inside columns, the boxes keep their layout location and the offsets of
// the boxes move the lines of text instead.
#[test]
fn link_paint_quads_of_text_inside_columns_take_the_line_offsets() {
    let layout = laid_out(
        "<style>@page{size:300px 200px;margin:0} body{margin:0} \
         div{columns:2;column-gap:0} p{margin:0;transform:translate(15px,3px)}</style>\
         <div><p><a href=/go>x</a></p></div>",
    );
    let page = layout.page(0).unwrap();
    let links: Vec<_> = page.links().collect();
    let quad = links[0].quads[0];
    assert_quad_near(
        links[0].paint_quads[0],
        [
            (quad.x + 15.0, quad.y + 3.0),
            (quad.x + quad.width + 15.0, quad.y + 3.0),
            (quad.x + quad.width + 15.0, quad.y + quad.height + 3.0),
            (quad.x + 15.0, quad.y + quad.height + 3.0),
        ],
    );
    let p = find(&page.dom(), page.dom().root(), "p").unwrap();
    assert_eq!(page.paint_transform(p), Some(PaintTransform::IDENTITY));
    // The runs of the paragraph are drawn at the same offset.
    let run = page
        .text_runs()
        .into_iter()
        .find(|run| run.text == "x")
        .unwrap();
    assert!(run.transform.is_none());
    assert!(
        (run.origin.0 - (quad.x + 15.0)).abs() < 1e-3,
        "{run:?} {quad:?}"
    );
}

// Each quad of a link that spans several lines is moved on its own.
#[test]
fn link_paint_quads_cover_every_line_of_a_link() {
    let layout = laid_out(
        "<style>@page{size:200px 200px;margin:0} body{margin:0} \
         p{margin:0;transform:translate(4px,2px)}</style><p><a href=/go>One<br>Two</a></p>",
    );
    let page = layout.page(0).unwrap();
    let links: Vec<_> = page.links().collect();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].quads.len(), 2);
    assert_eq!(links[0].paint_quads.len(), 2);
    for (quad, paint) in links[0].quads.iter().zip(&links[0].paint_quads) {
        assert_quad_near(
            *paint,
            [
                (quad.x + 4.0, quad.y + 2.0),
                (quad.x + quad.width + 4.0, quad.y + 2.0),
                (quad.x + quad.width + 4.0, quad.y + quad.height + 2.0),
                (quad.x + 4.0, quad.y + quad.height + 2.0),
            ],
        );
    }
}

// Layout includes the body's relative offset in its used coordinates;
// viewport-fixed geometry remains relative to the page area.
#[test]
fn link_paint_quads_of_a_fixed_box_leave_the_offsets_around_it() {
    let layout = laid_out(
        "<style>@page{size:200px 200px;margin:0} \
         body{margin:0;position:relative;left:10px;top:4px} \
         a{position:fixed;left:0;top:0;width:20px;height:10px}</style>\
         <div><span>x</span><a href=/go></a></div>",
    );
    let page = layout.page(0).unwrap();
    let span = find(&page.dom(), page.dom().root(), "span").unwrap();
    let a = find(&page.dom(), page.dom().root(), "a").unwrap();
    assert_eq!(page.paint_transform(span), Some(PaintTransform::IDENTITY));
    let body = page
        .fragments()
        .find(|fragment| page.dom().local_name(fragment.node()) == Some("body"))
        .expect("body box");
    assert_eq!((body.rect().x, body.rect().y), (10.0, 4.0));
    let fixed = page.paint_transform(a).unwrap();
    assert_eq!((fixed.e, fixed.f), (0.0, 0.0));
}

// A rotation about the box center turns the clickable rectangle into a
// quadrilateral in paint space.
#[test]
fn link_paint_quads_follow_a_rotation() {
    let layout = transformed_link_page("rotate(90deg)");
    let page = layout.page(0).unwrap();
    let links: Vec<_> = page.links().collect();
    assert_eq!(links[0].paint_quads.len(), 1);
    assert_quad_near(
        links[0].paint_quads[0],
        [(20.0, 0.0), (20.0, 20.0), (10.0, 20.0), (10.0, 0.0)],
    );
    let anchor = layout.anchors().get("t").unwrap().point;
    assert!((anchor.0 - 20.0).abs() < 1e-3 && anchor.1.abs() < 1e-3);
}

// spec: https://www.w3.org/TR/css-transforms-1/#transform-function-lists
// A singular transform paints nothing, so nothing is clickable.
#[test]
fn link_paint_quads_omit_a_singular_transform() {
    let layout = transformed_link_page("scale(0)");
    let page = layout.page(0).unwrap();
    let links: Vec<_> = page.links().collect();
    assert_eq!(links[0].quads.len(), 1);
    assert!(links[0].paint_quads.is_empty());
    let div = find(&page.dom(), page.dom().root(), "div").unwrap();
    assert_eq!(page.paint_transform(div), None);
    assert_eq!(
        layout.anchors().get("t").map(|anchor| anchor.point),
        Some((0.0, 0.0)),
        "a hidden target keeps its layout corner"
    );
}

#[test]
fn link_paint_quads_equal_layout_quads_without_motion() {
    let layout = transformed_link_page("none");
    let page = layout.page(0).unwrap();
    let links: Vec<_> = page.links().collect();
    assert_eq!(
        links[0].paint_quads,
        vec![[(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)]]
    );
    let div = find(&page.dom(), page.dom().root(), "div").unwrap();
    assert_eq!(page.paint_transform(div), Some(PaintTransform::IDENTITY));
    assert_eq!(page.paint_transform(NodeId(1_000_000)), None);
}

// HTML LS §15.3.8 gives tables a 2px border-spacing, which separates
// adjoining cells and also the outer cells from the table's edge
// (CSS 2.2 §17.6.1).
#[test]
fn table_cells_are_separated_by_the_ua_border_spacing() {
    let cell_x = |css: &str| {
        let result = laid_out(&format!(
            "<style>@page{{size:200px 100px;margin:0}} body{{margin:0}} \
             td{{padding:0;width:10px;height:10px}} {css}</style>\
             <table><tr><td>a</td><td>b</td></tr></table>"
        ));
        let page = result.page(0).unwrap();
        let cells: Vec<_> = page
            .fragments()
            .filter(|f| page.dom().local_name(f.node()) == Some("td"))
            .map(|f| (f.rect().x, f.rect().y))
            .collect();
        cells
    };
    assert_eq!(cell_x(""), [(2.0, 2.0), (14.0, 2.0)]);
    assert_eq!(cell_x("table{border-spacing:0}"), [(0.0, 0.0), (10.0, 0.0)]);
}

#[test]
fn inline_svg_payload_retains_the_whole_viewport_across_page_cuts() {
    let document = dom(
        "<style>@page{size:100px 100px;margin:10px}body{margin:0}svg{display:block;width:20px;height:180px;padding:5px;border:2px solid black}</style><svg xmlns='http://www.w3.org/2000/svg' width='20' height='180'><rect width='20' height='180' fill='red'/></svg>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    assert_eq!(layout.pages().count(), 3);
    for (index, page) in layout.pages().enumerate() {
        let fragment = page
            .fragments()
            .find(|f| page.dom().local_name(f.node()) == Some("svg"))
            .unwrap();
        let payload = prepared_svg(&page, &fragment).unwrap().unwrap();
        assert_eq!(
            payload.viewport,
            raikiri_traits::PaintRect::new(17.0, 17.0 - index as f32 * 80.0, 20.0, 180.0)
        );
        assert_eq!(payload.host_opacity, None);
        assert!(fragment.paint_rect().height < payload.viewport.height);
    }
}

#[test]
fn inline_svg_rejects_fixed_placements_not_represented_by_the_projection() {
    for placement in [
        "position:fixed;right:0;bottom:0",
        "position:fixed;left:10%;top:10%",
        "position:fixed;left:0;top:10%",
    ] {
        for nested in [false, true] {
            let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'><rect width='20' height='10'/></svg>";
            let body = if nested {
                format!("<div style='{placement};width:30px;height:20px'>{svg}</div>")
            } else {
                svg.replace("width='20'", &format!("style='{placement}' width='20'"))
            };
            let result = laid_out(&format!(
                "<style>@page{{size:100px 100px;margin:10px}}body{{margin:0}}svg{{display:block}}</style>{body}"
            ));
            let page = result.page(0).unwrap();
            let fragment = page
                .fragments()
                .find(|f| page.dom().local_name(f.node()) == Some("svg"))
                .unwrap();
            assert!(
                matches!(page.inline_svg(&fragment), Err(raikiri_svg::SvgSceneError::Svg(raikiri_svg::SvgError::InvalidDocument(message))) if message.contains("fixed placement")),
                "placement: {placement}; nested: {nested}"
            );
        }
    }
}

#[test]
fn inline_svg_payload_preserves_negative_fixed_offsets_on_each_page() {
    let document = dom(
        "<style>@page{size:100px 100px;margin:10px}body{margin:0}div{height:180px}svg{display:block;position:fixed;top:-5px;left:3px;width:20px;height:10px;padding:4px;border:2px solid black}</style><div></div><svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'><rect width='20' height='10' fill='red'/></svg>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    assert!(layout.pages().count() > 1);
    for page in layout.pages() {
        let fragment = page
            .fragments()
            .find(|f| page.dom().local_name(f.node()) == Some("svg"))
            .unwrap();
        assert_eq!(fragment.repeat(), Some(RepeatKind::EveryPage));
        assert_eq!(fragment.paint_rect().y, 5.0);
        assert_eq!(
            prepared_svg(&page, &fragment).unwrap().unwrap().viewport,
            raikiri_traits::PaintRect::new(19.0, 11.0, 20.0, 10.0)
        );
    }
}

#[test]
fn text_fragments_have_no_element_content_box() {
    let document = dom("<p>content</p>");
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let page = layout.page(0).unwrap();
    let text = page
        .fragments()
        .find(|f| f.kind() == FragmentKind::Text)
        .unwrap();
    assert_eq!(text.content_rect(), None);
    assert!(page.inline_svg(&text).unwrap().is_none());
}

#[test]
fn inline_svg_payload_skips_empty_content_boxes() {
    for style in ["width:0;height:10px", "width:10px;height:0"] {
        let document = dom(&format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10' style='display:block;{style}'><rect width='10' height='10'/></svg>"
        ));
        let layout = completed(
            layout(
                &document,
                PageDefaults::default(),
                LayoutConfig::default(),
                LayoutOptions::new(),
            )
            .unwrap(),
        );
        let page = layout.page(0).unwrap();
        let fragment = page
            .fragments()
            .find(|f| page.dom().local_name(f.node()) == Some("svg"))
            .unwrap();
        assert!(page.inline_svg(&fragment).unwrap().is_none());
    }
}

#[test]
fn inline_svg_payload_reports_unsupported_resources() {
    let document = dom(
        "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10' style='display:block'><image href='https://example.invalid/image.png' width='10' height='10'/></svg>",
    );
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let page = layout.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    assert!(matches!(
        page.inline_svg(&fragment),
        Err(raikiri_svg::SvgSceneError::Svg(
            raikiri_svg::SvgError::ExternalReference
        ))
    ));
}

#[test]
fn inline_svg_payload_reports_source_preparation_limits() {
    let source = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'><style>{}</style>{}</svg>",
        "rect {fill:red}".repeat(257),
        "<rect width='1' height='1'/>".repeat(256),
    );
    raikiri_svg::SvgDocument::parse(source.as_bytes()).expect("initial source is admitted");
    let document = dom(&source);
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let page = layout.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    assert!(matches!(
        page.inline_svg(&fragment),
        Err(raikiri_svg::SvgSceneError::Svg(
            raikiri_svg::SvgError::InvalidDocument(message)
        )) if message.contains("selector freezing resource limit")
    ));
}

#[test]
fn inline_svg_font_family_escapes_round_trip_through_source_export() {
    let layout = laid_out(
        r#"<style>body{font-family:'A\\B\"C\a D\d E\c F'}svg{display:block}</style><svg width='20' height='10'><text>TEST</text></svg>"#,
    );
    let page = layout.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|fragment| page.dom().local_name(fragment.node()) == Some("svg"))
        .unwrap();
    let family = page.computed(fragment.node()).unwrap().font_family[0].as_str();
    assert_eq!(family, "A\\B\"C\nD\rE\u{c}F");
    let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
    assert!(svg.source.contains("font-family:"));
    raikiri_svg::SvgDocument::parse(svg.source.as_bytes()).unwrap();
}

#[test]
fn inline_svg_document_css_hides_descendants() {
    for css in [
        "body > svg rect:first-child{display:none}",
        ".muted{opacity:0}",
        ".muted{visibility:hidden}",
    ] {
        let result = laid_out(&format!(
            "<style>body{{margin:0}}svg{{display:block}}{css}</style><svg width='20' height='10'><rect class='muted' width='20' height='10' fill='red'/></svg>"
        ));
        let page = result.page(0).unwrap();
        let fragment = page
            .fragments()
            .find(|fragment| page.dom().local_name(fragment.node()) == Some("svg"))
            .unwrap();
        let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
        let image = raikiri_svg::SvgDocument::parse(svg.source.as_bytes())
            .unwrap()
            .rasterize(
                raikiri_svg::SvgViewport {
                    width: 20.0,
                    height: 10.0,
                },
                raikiri_svg::SvgRootStyle::default(),
                None,
            )
            .unwrap();
        assert_eq!(image.rgba[(5 * 20 + 5) * 4 + 3], 0, "document CSS: {css}");
    }
}

#[test]
fn inline_svg_definitions_keep_instance_relative_fonts() {
    let result = laid_out(
        "<style>body{font-size:12px}svg{display:block}</style><svg width='100' height='40'><defs><g id='label' style='font-size:2em;font-weight:bolder'><text y='20'>TEST</text></g></defs><use href='#label' style='font-size:10px;font-weight:200'/></svg>",
    );
    let page = result.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|fragment| page.dom().local_name(fragment.node()) == Some("svg"))
        .unwrap();
    let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
    assert!(
        svg.source.contains("font-size:2em"),
        "relative size was frozen before use instantiation: {}",
        svg.source
    );
    assert!(
        svg.source.contains("font-weight:bolder"),
        "relative weight was frozen before use instantiation: {}",
        svg.source
    );
}

#[test]
fn inline_svg_definitions_resolve_ideographic_and_character_font_sizes_per_instance() {
    // A 1em square measures the font size resolved inside the use instance:
    // `ic` and `ch` keep their 1em and 0.5em fallbacks relative to it.
    for (font_size, size_px) in [("2ic", 8), ("3ch", 6)] {
        let result = laid_out(&format!(
            "<style>body{{font-size:16px}}svg{{display:block}}</style><svg width='20' height='20'><defs><g id='box' style='font-size:{font_size}'><rect width='1em' height='1em'/></g></defs><use href='#box' style='font-size:4px'/></svg>"
        ));
        let page = result.page(0).unwrap();
        let fragment = page
            .fragments()
            .find(|fragment| page.dom().local_name(fragment.node()) == Some("svg"))
            .unwrap();
        let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
        let image = raikiri_svg::SvgDocument::parse(svg.source.as_bytes())
            .unwrap()
            .rasterize(
                raikiri_svg::SvgViewport {
                    width: 20.0,
                    height: 20.0,
                },
                raikiri_svg::SvgRootStyle::default(),
                None,
            )
            .unwrap();
        let alpha = |offset: usize| image.rgba[(offset * 20 + offset) * 4 + 3];
        assert_eq!(alpha(size_px - 1), 255, "{font_size}: {}", svg.source);
        assert_eq!(alpha(size_px + 1), 0, "{font_size}: {}", svg.source);
    }
}

#[test]
fn inline_svg_inherited_font_size_below_a_relative_size_keeps_the_parent_size() {
    // The inheriting group must use its parent's 8px, not apply 0.5 again.
    for font_size in ["0.5ic", "0.5em", "50%"] {
        let result = laid_out(&format!(
            "<style>body{{font-size:16px}}svg{{display:block}}</style><svg width='20' height='20'><g style='font-size:{font_size}'><g style='font-size:inherit'><rect width='1em' height='1em'/></g></g></svg>"
        ));
        let page = result.page(0).unwrap();
        let fragment = page
            .fragments()
            .find(|fragment| page.dom().local_name(fragment.node()) == Some("svg"))
            .unwrap();
        let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
        let image = raikiri_svg::SvgDocument::parse(svg.source.as_bytes())
            .unwrap()
            .rasterize(
                raikiri_svg::SvgViewport {
                    width: 20.0,
                    height: 20.0,
                },
                raikiri_svg::SvgRootStyle::default(),
                None,
            )
            .unwrap();
        let alpha = |offset: usize| image.rgba[(offset * 20 + offset) * 4 + 3];
        assert_eq!(alpha(7), 255, "{font_size}: {}", svg.source);
        assert_eq!(alpha(9), 0, "{font_size}: {}", svg.source);
    }
}

#[test]
fn inline_svg_descendant_font_hints_and_relative_keywords_survive_export() {
    for (attributes, expected) in [
        ("font-size='18'", "font-size:18px"),
        ("style='font-size:larger'", "font-size:larger"),
        ("style='font-size:smaller'", "font-size:smaller"),
        ("style='font-weight:lighter'", "font-weight:lighter"),
    ] {
        let result = laid_out(&format!(
            "<svg width='100' height='40'><defs><g id='label' {attributes}><text y='20'>TEST</text></g></defs><use href='#label'/></svg>"
        ));
        let page = result.page(0).unwrap();
        let fragment = page
            .fragments()
            .find(|fragment| page.dom().local_name(fragment.node()) == Some("svg"))
            .unwrap();
        let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
        assert!(svg.source.contains(expected), "{}", svg.source);
        raikiri_svg::SvgDocument::parse(svg.source.as_bytes()).unwrap();
    }
}

#[test]
fn inline_svg_definitions_export_absolute_size_keywords_as_computed_px() {
    // SVG renderers such as usvg treat `<absolute-size>` keywords as steps
    // from the parent's size (`medium` keeps it, `small` divides it by 1.2),
    // so a keyword must not reach the renderer as written: `small` under the
    // 4px use instance would draw a 3.3px square instead of 14.2px (8/9 of 16px).
    let result = laid_out(
        "<style>body{font-size:16px}svg{display:block}</style><svg width='20' height='20'><defs><rect id='box' style='font-size:small' width='1em' height='1em'/></defs><use href='#box' style='font-size:4px'/></svg>",
    );
    let page = result.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|fragment| page.dom().local_name(fragment.node()) == Some("svg"))
        .unwrap();
    let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
    assert!(
        svg.source.contains("font-size:14.222222px"),
        "{}",
        svg.source
    );
    let image = raikiri_svg::SvgDocument::parse(svg.source.as_bytes())
        .unwrap()
        .rasterize(
            raikiri_svg::SvgViewport {
                width: 20.0,
                height: 20.0,
            },
            raikiri_svg::SvgRootStyle::default(),
            None,
        )
        .unwrap();
    let alpha = |offset: usize| image.rgba[(offset * 20 + offset) * 4 + 3];
    assert_eq!(alpha(13), 255, "{}", svg.source);
    assert_eq!(alpha(15), 0, "{}", svg.source);
}

fn svg_document_ink(html: &str) -> Vec<u8> {
    let result = laid_out(html);
    let page = result.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|fragment| page.dom().local_name(fragment.node()) == Some("svg"))
        .unwrap();
    let svg = prepared_svg(&page, &fragment).unwrap().unwrap();
    raikiri_svg::SvgDocument::parse(svg.source.as_bytes())
        .unwrap()
        .rasterize(
            raikiri_svg::SvgViewport {
                width: 20.0,
                height: 10.0,
            },
            raikiri_svg::SvgRootStyle::default(),
            None,
        )
        .unwrap()
        .rgba
}

#[test]
fn inline_svg_document_css_resolves_vars_rollback_and_original_selectors() {
    for css in [
        "body{--alpha:.25}body > svg rect{opacity:var(--alpha)}",
        "@layer low,high;@layer low{rect{opacity:.25}}@layer high{rect{opacity:var(--missing,revert-layer)}}",
        "rect[opacity]{opacity:.25!important}",
        "rect[opacity='.75']{opacity:.25!important}",
        "body > svg rect[opacity='.75']{opacity:.25!important}",
    ] {
        let rgba = svg_document_ink(&format!(
            "<style>svg{{display:block}}{css}</style><svg width='20' height='10'><rect opacity='.75' width='20' height='10' fill='red'/></svg>"
        ));
        assert!(
            (63..=65).contains(&rgba[(5 * 20 + 5) * 4 + 3]),
            "CSS: {css}; actual alpha {}",
            rgba[(5 * 20 + 5) * 4 + 3]
        );
    }
}

#[test]
fn inline_svg_document_css_keeps_inheritance_inside_use_instances() {
    let rgba = svg_document_ink(
        "<style>svg{display:block}.instance{opacity:.5}.template{opacity:inherit}</style><svg width='20' height='10'><defs><g id='r' class='template'><rect width='20' height='10' fill='red'/></g></defs><use class='instance' href='#r'/></svg>",
    );
    assert!(
        (63..=65).contains(&rgba[(5 * 20 + 5) * 4 + 3]),
        "actual alpha {}",
        rgba[(5 * 20 + 5) * 4 + 3]
    );
}

#[test]
fn inline_svg_document_current_color_inherits_from_the_use_instance() {
    for value in ["inherit", "currentColor"] {
        let rgba = svg_document_ink(&format!(
            "<style>svg{{display:block}}.instance{{color:blue}}.template{{color:{value}}}</style><svg width='20' height='10'><defs><g id='r' class='template'><rect width='20' height='10' fill='currentColor'/></g></defs><use class='instance' href='#r'/></svg>"
        ));
        assert_eq!(
            &rgba[(5 * 20 + 5) * 4..(5 * 20 + 5) * 4 + 4],
            &[0, 0, 255, 255],
            "color: {value}"
        );
    }
}

#[test]
fn margin_boxes_resolve_page_counters_on_each_page() {
    let document = dom("<style>@page{size:300px 200px;margin:40px;\
         @bottom-center{content:'p.' counter(page) ' / ' counter(pages)}}\
         @page :first{@top-center{content:'FIRST ONLY';background:#fcc}\
         @bottom-center{content:none}}\
         body{margin:0}div{height:100px}</style><div></div><div></div><div></div>");
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    assert_eq!(layout.page_count(), 3);
    let first = layout.page(0).unwrap().margin_boxes();
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(first[0].slot, crate::PageMarginBoxSlot::TopCenter);
    assert_eq!(first[0].content, "FIRST ONLY");
    assert!(first[0].background_color.is_some());
    assert!(!first[0].text_runs().is_empty());
    for index in 1..3 {
        let boxes = layout.page(index).unwrap().margin_boxes();
        assert_eq!(boxes.len(), 1, "{boxes:?}");
        assert_eq!(boxes[0].slot, crate::PageMarginBoxSlot::BottomCenter);
        assert_eq!(boxes[0].content, format!("p.{} / 3", index + 1));
        let runs = boxes[0].text_runs();
        assert!(!runs.is_empty());
        assert!(runs.iter().all(|run| run.origin.1 > 160.0));
    }
}

#[test]
fn right_page_counters_use_the_increment_of_the_paired_left_page() {
    let document = dom("<style>@page{size:300px 200px;margin:40px}\
         @page :left{counter-increment:page 2}\
         @page :right{counter-increment:page 0;\
         @bottom-center{content:'p.' counter(page)}}\
         body{margin:0}div{height:100px}</style>\
         <div></div><div></div><div></div><div></div>");
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    assert_eq!(layout.page_count(), 4);
    let contents: Vec<Vec<String>> = layout
        .pages()
        .map(|page| {
            page.margin_boxes()
                .into_iter()
                .map(|margin_box| margin_box.content)
                .collect()
        })
        .collect();
    // Right pages skip their own step and count the left pages before them.
    assert_eq!(
        contents,
        [
            vec!["p.0".to_owned()],
            vec![],
            vec!["p.2".to_owned()],
            vec![]
        ]
    );
}

// The page border and padding inset the page area, so an auto-width block
// fills the space inside them instead of overflowing the right inset.
#[test]
fn layout_auto_width_blocks_fill_the_page_area_inside_page_padding_and_border() {
    let doc = dom(
        "<style>body{margin:0} @page{size:100px 100px;margin:10px;padding:5px;border:2px solid} div{height:10px}</style><div></div>",
    );
    let result = completed(
        layout(
            &doc,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let page = result.page(0).unwrap();
    let rect = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("div"))
        .unwrap()
        .rect();
    assert_eq!(rect, raikiri_traits::PaintRect::new(17.0, 17.0, 66.0, 10.0));
}

#[test]
fn the_laid_out_document_keeps_the_base_url_its_images_were_fetched_with() {
    let document = dom("<p style='background-image:url(bg.png)'>x</p>");
    assert_eq!(document.dom().base_url(), None);
    let base = url::Url::parse("https://example.test/dir/page.html").unwrap();
    let resources = crate::RenderResources::new().base_url(base.clone());
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new().resources(&resources),
        )
        .unwrap(),
    );
    assert_eq!(layout.base_url(), Some(&base));
    assert_eq!(layout.out.document.base_url(), Some(&base));
}

#[test]
fn a_layout_without_a_base_url_uses_the_parse_time_base_url() {
    let base = url::Url::parse("https://example.test/dir/page.html").unwrap();
    let document = crate::parse_html_with_resources(
        "<p style='background-image:url(bg.png)'>x</p>".as_bytes(),
        &crate::RenderResources::new().base_url(base.clone()),
    )
    .expect("parse");
    assert_eq!(document.dom().base_url(), Some(&base));
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    // Images, fonts and paint all resolve against it.
    assert_eq!(layout.base_url(), Some(&base));
    assert_eq!(layout.out.document.base_url(), Some(&base));
}

/// The pages of a named page with another page area come from a layout of
/// their own, and the root box on each comes from the layout of its page:
/// it spans that page area and continues the flow of the pages before it.
#[test]
fn the_root_box_on_a_named_page_comes_from_the_layout_of_that_page() {
    let layout = laid_out(
        "<style>@page{size:200px 100px;margin:0} @page wide{size:300px 150px;margin:10px} \
         body{margin:0} html{border-top:4px solid}</style>\
         <div style=\"height:146px\"></div><div style=\"page:wide;height:200px\"></div>",
    );
    assert_eq!(layout.page_count(), 4);
    let boxes: Vec<PaintRect> = (0..4)
        .map(|index| layout.page(index).unwrap().root_box().unwrap().border_box)
        .collect();
    // The first two pages: the root starts at the top of the first page and
    // goes on past the second. Only its start is pinned here: their layout
    // ends it after the named page's content, which it places on a page of
    // its own size.
    assert_eq!((boxes[0].x, boxes[0].y, boxes[0].width), (0.0, 0.0, 200.0));
    assert_eq!(
        (boxes[1].x, boxes[1].y, boxes[1].width),
        (0.0, -100.0, 200.0)
    );
    assert!(boxes[1].y + boxes[1].height > 100.0, "{:?}", boxes[1]);
    // The wide pages: the root spans their page area, starts the 150px of
    // flow before them above it, and ends after the 200px block on them.
    assert_eq!(boxes[2], PaintRect::new(10.0, -140.0, 280.0, 350.0));
    assert_eq!(boxes[3], PaintRect::new(10.0, -270.0, 280.0, 350.0));
}

/// A root whose top margin a page break cuts keeps its place on the first
/// page: a later page sees the box continue from above it, the margin not
/// repeated.
#[test]
fn a_later_page_sees_the_root_continue_without_its_top_margin() {
    let layout = laid_out(
        "<style>@page{size:200px 100px;margin:0} body{margin:0} html{margin-top:30px}</style>\
         <div style=\"height:50px;break-after:page\"></div><div style=\"height:50px\"></div>",
    );
    assert_eq!(layout.page_count(), 2);
    let first = layout.page(0).unwrap().root_box().unwrap().border_box;
    let second = layout.page(1).unwrap().root_box().unwrap().border_box;
    assert_eq!((first.y, first.height), (30.0, 120.0));
    assert_eq!((second.y, second.height), (-70.0, 120.0));
}

#[test]
fn root_box_keeps_its_used_height_when_the_page_count_is_deferred() {
    let result = laid_out(
        "<style>@page { size: 200px 100px; margin: 0 } body { margin: 0 }</style>\
         <div style=\"height: 250px\"></div>",
    );
    assert_eq!(result.page_count(), 3);
    let page = result.page(1).expect("second page");
    let root = page.root_box().expect("root box");
    assert_eq!(root.border_box.y, -100.0);
    assert_eq!(root.border_box.height, 250.0);
    // Deferring the page count changes metadata, not the laid-out root box.
    let streamed = page.with_deferred_page_count(999_999_999);
    assert_eq!(
        streamed.root_box().expect("root box").border_box.height,
        250.0
    );
}

#[test]
fn a_node_is_reported_once_with_its_first_reason() {
    let mut once = OncePerNode::default();
    once.extend([
        (NodeId(3), "first"),
        (NodeId(1), "other"),
        (NodeId(3), "again"),
    ]);
    // Another layout reports node 3 again and node 2 for the first time.
    once.extend([(NodeId(3), "later"), (NodeId(2), "new")]);
    assert_eq!(
        once.entries,
        [
            (NodeId(3), "first"),
            (NodeId(1), "other"),
            (NodeId(2), "new")
        ]
    );
}

#[test]
fn reports_are_the_ones_a_scan_of_the_kept_entries_keeps() {
    let mut seed: u64 = 0xD1B5_4A32_D192_ED03;
    let mut next = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let reasons = ["a", "b", "c"];
    let (mut dropped, mut kept) = (0, 0);
    for _ in 0..1_000 {
        let mut once = OncePerNode::default();
        let mut by_scan: Vec<(NodeId, &'static str)> = Vec::new();
        for _ in 0..next(4) {
            let layout: Vec<_> = (0..next(12))
                .map(|_| (NodeId(next(10) as u64), reasons[next(3)]))
                .collect();
            for entry in &layout {
                if by_scan.iter().any(|(node, _)| *node == entry.0) {
                    dropped += 1;
                } else {
                    by_scan.push(*entry);
                }
            }
            once.extend(layout.iter().copied());
        }
        assert_eq!(once.entries, by_scan);
        kept += by_scan.len();
    }
    assert!(
        kept > 1_000 && dropped > 500,
        "kept {kept}, dropped {dropped}"
    );
}

#[test]
fn the_reports_of_many_nodes_are_collected_in_linear_time() {
    let count = 200_000;
    let entries: Vec<(NodeId, &'static str)> = (0..count).map(|n| (NodeId(n), "reason")).collect();
    let mut once = OncePerNode::default();
    let start = std::time::Instant::now();
    once.extend(entries.iter().copied());
    // The next page layout reports every one of them again.
    once.extend(entries.iter().copied());
    let elapsed = start.elapsed();
    assert_eq!(once.entries, entries);
    // Looking each node up takes milliseconds; scanning the kept entries for
    // every report takes seconds at this size.
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "{elapsed:?} for {count} nodes"
    );
}

/// The transform a page stylesheet gives an element of an inline SVG reaches
/// the export as one `matrix()`, with its percentages resolved against the
/// element's reference box.
#[test]
fn inline_svg_export_resolves_stylesheet_transforms_against_the_reference_box() {
    let result = laid_out(
        "<style>@page{size:300px 300px;margin:0}svg{display:block}#a{transform-box:fill-box;transform:translateX(10px) translateY(5%) scaleX(2) scaleY(1) scale(0.5,1) skewX(0deg) skewY(0deg) skew(0deg,0deg) rotate(0deg) matrix(1,0,0,1,0,0) translate(calc(10% + 1px),0px)}#b{transform:none;transform-origin:right 10px}</style><svg width='200' height='200'><rect id='a' x='0' y='0' width='100' height='40'/><rect id='b' width='10' height='10' transform='scale(2)'/></svg>",
    );
    let page = result.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    let payload = prepared_svg(&page, &fragment).unwrap().unwrap();
    assert!(
        payload.source.contains("id=\"a\"")
            && payload
                .source
                .contains("transform=\"matrix(1 0 0 1 21 2)\""),
        "{}",
        payload.source
    );
    assert!(
        payload.source.contains("transform=\"matrix(1 0 0 1 0 0)\""),
        "{}",
        payload.source
    );
}

/// A presentation attribute `transform-origin` takes the reference box that a
/// page stylesheet's `transform-box` names.
#[test]
fn inline_svg_attribute_origin_takes_the_stylesheet_reference_box() {
    let result = laid_out(
        "<style>@page{size:100px 100px;margin:0}svg{display:block}rect{transform-box:fill-box}</style><svg width='40' height='40'><rect x='20' width='20' height='10' fill='blue' transform='rotate(90)' transform-origin='center'/></svg>",
    );
    let page = result.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("svg"))
        .unwrap();
    let payload = prepared_svg(&page, &fragment).unwrap().unwrap();
    let prepared = raikiri_svg::SvgDocument::parse(payload.source.as_bytes()).unwrap();
    let image = prepared
        .rasterize(
            raikiri_svg::SvgViewport {
                width: 40.0,
                height: 40.0,
            },
            raikiri_svg::SvgRootStyle::default(),
            None,
        )
        .unwrap();
    let pixel = |x: usize, y: usize| &image.rgba[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4];
    // Turned about its own center (30, 5), the rect covers x 25..35, y -5..15.
    assert_eq!(pixel(30, 12), &[0, 0, 255, 255]);
    assert_eq!(pixel(22, 2), &[0, 0, 0, 0]);
}

#[test]
fn negative_levels_are_shared_across_pages_but_not_first_line_modes() {
    let document = dom("<style>@page{size:200px 100px;margin:0}body{margin:0}
         section{display:flex;height:100px}span{display:contents}
         i{z-index:-1}b{z-index:-3}i::first-line{opacity:.5}</style>
         <section><span><i id='a'>A</i></span><b id='b'>B</b></section>
         <section><i id='c'>C</i><b id='d'>D</b></section>");
    let layout = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let caches = layout.page(0).unwrap().caches.unwrap();
    assert!(caches.negative_levels.get().is_none());
    for (index, expected) in [(1, ["d", "c"]), (0, ["b", "a"])] {
        let page = layout.page(index).unwrap();
        assert!(std::ptr::eq(caches, page.caches.unwrap()));
        let events = page.paint_order();
        assert!(!caches.negative_levels.get().unwrap().is_empty());
        if index == 1 {
            assert!(caches.run_negative_levels.get().is_none());
        }
        let direct = page.document.page_paint_order(page.cascade, index, None);
        assert_eq!(format!("{events:?}"), format!("{direct:?}"));
        let runs = page.text_runs();
        let with_runs = page.paint_order_for_text_runs(&runs);
        assert!(!caches.run_negative_levels.get().unwrap().is_empty());
        let direct = page
            .document
            .page_paint_order_for_text_runs(page.cascade, index, &runs);
        assert_eq!(format!("{with_runs:?}"), format!("{direct:?}"));
        for list in [events, with_runs] {
            let view = page.dom();
            let ids: Vec<_> = list
                .into_iter()
                .filter_map(|event| match event {
                    PaintEvent::Box(f) => view.attr(f.node(), "id"),
                    _ => None,
                })
                .collect();
            assert_eq!(ids, expected);
        }
    }
}
