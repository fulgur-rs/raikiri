//! A chart written inline as a data block is drawn as a vector image by a
//! consumer renderer (here fulgur-chart), set in the same font the renderer
//! measured its labels with.

use raikiri_html::{
    FontCollectionBuilder, ImageContent, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::vector::{Node, VectorImage};
use raikiri_traits::{
    DataBlock, DataBlockError, DataBlockRenderer, LayoutConfig, PageDefaults, WarningKind,
};

const CHART: &str = "application/vnd.fulgur.chart+json";

struct FulgurCharts;

impl DataBlockRenderer for FulgurCharts {
    fn accepts(&self, mime_type: &str) -> bool {
        mime_type == CHART
    }

    fn render_svg(&self, block: DataBlock<'_>) -> Result<String, DataBlockError> {
        let spec = fulgur_chart::frontend::chartjs::parse(block.text, false)
            .map_err(DataBlockError::new)?;
        let limits = fulgur_chart::guard::InputLimits::default();
        fulgur_chart::guard::validate_spec(&spec, &limits).map_err(DataBlockError::new)?;
        fulgur_chart::render::render_chart_with_font_and_limits(
            &spec,
            fulgur_chart::font::DEFAULT_FONT,
            &limits,
        )
        .map_err(DataBlockError::new)
    }
}

fn text_runs(scene: &VectorImage) -> usize {
    fn count(nodes: &[Node]) -> usize {
        nodes
            .iter()
            .map(|node| match node {
                Node::Text(_) => 1,
                Node::Group(group) => count(&group.children),
                _ => 0,
            })
            .sum()
    }
    count(&scene.root.children)
}

#[test]
fn an_inline_chart_is_a_vector_image_with_text() {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            fulgur_chart::font::DEFAULT_FAMILY,
            fulgur_chart::font::DEFAULT_FONT.to_vec(),
        )
        .build()
        .unwrap();
    let renderer = FulgurCharts;
    let resources = RenderResources::new().fonts(fonts);
    let images = raikiri_net::ImageResolver::new_with_svg_fonts(
        raikiri_net::FileNetworkProvider,
        std::sync::Arc::new(resources.svg_fonts()),
    );
    let resources = resources
        .replaced_resolver(&images)
        .image_pixel_source(&images)
        .data_block_renderer(&renderer);
    let html = r#"<!doctype html><style>@page{size:600px 400px;margin:0}body{margin:0}#sales{display:block;width:400px}</style><body>
<script type="application/vnd.fulgur.chart+json" id="sales" aria-label="月別売上">
{"type":"bar","data":{"labels":["1月","2月","3月"],"datasets":[{"label":"売上","data":[120,200,150]}]},
 "options":{"plugins":{"title":{"display":true,"text":"Monthly <Revenue> & more"}}}}
</script>
<script type="application/vnd.fulgur.chart+json">{"type":"nonsense"}</script>"#;
    let document = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(result) = layout(
        &document,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("layout must complete")
    };
    // The broken spec is reported and leaves no image.
    let warnings = result.warnings();
    assert!(
        warnings.iter().any(
            |warning| matches!(warning.kind, WarningKind::ResourceFallback { .. })
                && warning
                    .details
                    .contains("application/vnd.fulgur.chart+json")
        ),
        "{warnings:?}"
    );
    let page = result.page(0).unwrap();
    let images: Vec<_> = page
        .fragments()
        .filter(|fragment| page.dom().local_name(fragment.node()) == Some("img"))
        .collect();
    let [fragment] = &images[..] else {
        panic!("one chart image, got {}", images.len())
    };
    let source = resources.image_pixel_source_ref().unwrap();
    let image = page.placed_image(fragment, source).unwrap();
    // 800×450 by default, scaled to the 400px width the author gave it.
    assert_eq!((image.rect.width, image.rect.height), (400.0, 225.0));
    let ImageContent::Vector(scene) = &image.content else {
        panic!("a chart is a scene, got {:?}", image.content)
    };
    assert!(
        text_runs(scene) >= 4,
        "the title, labels and ticks are text"
    );
}
