use super::super::*;
use crate::parse_html_with_resources;
use raikiri_style::ComputedLengthPercentageOrAuto;

fn run(html: &str) -> PipelineOutput {
    let doc = parse_html_with_resources(html.as_bytes(), &RenderResources::new()).expect("parse");
    match run_pipeline(
        &doc,
        PageDefaults::default(),
        &LayoutConfig::default(),
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: false,
            resume: None,
            shared_fetches: None,
        },
    )
    .expect("pipeline")
    {
        PipelineRun::Completed(out) => *out,
        PipelineRun::Aborted | PipelineRun::NotResumed => panic!("unexpected abort"),
    }
}

/// The computed `(width, height)` of the element whose `id` is `id`.
fn size_of(
    out: &PipelineOutput,
    id: &str,
) -> (
    ComputedLengthPercentageOrAuto,
    ComputedLengthPercentageOrAuto,
) {
    let node = (0..out.document.node_count())
        .find(|&node| out.document.element_attribute(node, "id") == Some(id))
        .expect("element");
    let computed = &out.cascade.computed[node];
    (computed.width.clone(), computed.height.clone())
}

#[test]
fn viewport_lengths_resolve_against_the_first_page_area() {
    let out = run("<style>\
        @page { size: 400px 200px; margin: 20px }\
        body { margin: 0 }\
        #a { width: 50vw; height: 100vh }\
        #b { width: 10vmin; height: 10vmax }\
        #c { width: 100svw; height: 50dvh }\
        </style><div id=a></div><div id=b></div><div id=c></div>");
    use ComputedLengthPercentageOrAuto::Px;
    assert_eq!(size_of(&out, "a"), (Px(180.0), Px(160.0)));
    assert_eq!(size_of(&out, "b"), (Px(16.0), Px(36.0)));
    assert_eq!(size_of(&out, "c"), (Px(360.0), Px(80.0)));
}

#[test]
fn a_full_viewport_block_fills_one_page() {
    let out = run("<style>\
        @page { size: 400px 200px; margin: 20px }\
        body { margin: 0 } div { height: 100vh }\
        </style><div></div><div></div>");
    assert_eq!(out.slices.len(), 2);
}

#[test]
fn the_viewport_is_the_first_page_area_inside_its_padding_and_border() {
    let out = run("<style>\
        @page { size: 400px 200px; margin: 20px }\
        @page :first { padding: 10px; border: 5px solid }\
        body { margin: 0 } #a { width: 100vw; height: 100vh }\
        </style><div id=a></div>");
    use ComputedLengthPercentageOrAuto::Px;
    assert_eq!(size_of(&out, "a"), (Px(330.0), Px(130.0)));
}

#[test]
fn a_named_first_page_gives_the_viewport() {
    let out = run("<style>\
        @page { size: 400px 200px; margin: 20px }\
        @page cover { margin: 50px }\
        body { margin: 0 } #a { page: cover; width: 100vw; height: 100vh }\
        </style><div id=a></div>");
    use ComputedLengthPercentageOrAuto::Px;
    assert_eq!(size_of(&out, "a"), (Px(300.0), Px(100.0)));
}

#[test]
fn page_context_declarations_with_viewport_lengths_are_dropped() {
    let out = run("<style>\
        @page { size: 400px 200px; margin: 20px; margin: 10vh }\
        body { margin: 0 } #a { width: 100vw }\
        </style><div id=a></div>");
    use ComputedLengthPercentageOrAuto::Px;
    assert_eq!(size_of(&out, "a").0, Px(360.0));
}

#[test]
fn marker_images_are_sized_in_the_final_viewport() {
    // A viewBox-only SVG marker is one em square, and the em here is
    // relative to the named first page's area, not the provisional one.
    let out = run("<style>\
        @page { size: 400px 200px; margin: 20px }\
        @page cover { margin: 50px }\
        body { margin: 0 }\
        li { page: cover; font-size: 10vh; list-style: inside url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 viewBox=%220 0 10 10%22%3E%3Crect width=%2210%22 height=%2210%22/%3E%3C/svg%3E') }\
        </style><li>one</li>");
    let item = out
        .cascade
        .computed
        .iter()
        .position(|cv| cv.display == raikiri_style::DisplayValue::ListItem)
        .expect("list item");
    let size = out
        .document
        .list_marker_image_size(item)
        .expect("prepared marker");
    assert_eq!((size.width, size.height), (10.0, 10.0));
}

#[test]
fn vi_and_vb_follow_a_vertical_root() {
    let out = run("<style>\
        @page { size: 400px 200px; margin: 20px }\
        html { writing-mode: vertical-rl } body { margin: 0 }\
        #a { width: 50vi; height: 50vb }\
        </style><div id=a></div>");
    use ComputedLengthPercentageOrAuto::Px;
    assert_eq!(size_of(&out, "a"), (Px(80.0), Px(180.0)));
}

#[test]
fn a_viewport_calc_through_var_resolves_for_text_decoration_and_shadow() {
    let out = run("<style>\
        @page { size: 400px 200px; margin: 20px }\
        body { margin: 0 }\
        #a { --o: calc(10vh); text-underline-offset: var(--o); text-shadow: var(--o) 0 }\
        </style><div id=a>x</div>");
    let node = (0..out.document.node_count())
        .find(|&node| out.document.element_attribute(node, "id") == Some("a"))
        .expect("element");
    let computed = &out.cascade.computed[node];
    assert_eq!(
        computed.text_underline_offset,
        raikiri_style::ComputedTextUnderlineOffset::Length(raikiri_style::ComputedLength(16.0))
    );
    assert_eq!(
        computed.text_shadow[0].offset_x,
        raikiri_style::ComputedLength(16.0)
    );
}

/// The computed font size of the root element, and the first page's margin
/// and page area width.
fn root_font_and_first_page(out: &PipelineOutput) -> (f32, f32, f32) {
    let root = (0..out.document.node_count())
        .find(|&node| out.document.element_attribute(node, "id") == Some("root"))
        .expect("root");
    let geometry = &out.geometries[0];
    (
        out.cascade.computed[root].font_size.px(),
        geometry.margins.left,
        geometry.content_box.width,
    )
}

#[test]
fn a_viewport_root_font_and_em_page_margins_settle_together() {
    // The page area is 400 - 2em wide and the root's em is 10% of it, so
    // both settle at 1000 / 3 and 100 / 3.
    let out = run("<html id=root><style>\
        @page { size: 400px 200px; margin: 1em }\
        html { font-size: 10vw } body { margin: 0 }\
        #a { width: 100vw; height: 100vh }\
        </style><div id=a></div>");
    let (font_size, margin, area_width) = root_font_and_first_page(&out);
    assert!((area_width - 1000.0 / 3.0).abs() < 0.05, "{area_width}");
    assert!((font_size - area_width / 10.0).abs() < 0.01, "{font_size}");
    assert!((margin - font_size).abs() < 0.01, "{margin} vs {font_size}");
    let (width, height) = size_of(&out, "a");
    let ComputedLengthPercentageOrAuto::Px(width) = width else {
        panic!("{width:?}")
    };
    let ComputedLengthPercentageOrAuto::Px(height) = height else {
        panic!("{height:?}")
    };
    assert!((width - area_width).abs() < 0.05, "{width}");
    assert!(
        (height - out.geometries[0].content_box.height).abs() < 0.05,
        "{height}"
    );
}

#[test]
fn page_margins_that_outgrow_the_root_font_keep_the_first_page_context() {
    // Each em of margin moves the page area by more than the em itself
    // changes, so the passes get no closer. The layout keeps the first page
    // context and the element cascade of its page area: 400 - 12em at the
    // provisional root font of 20.8px.
    let out = run("<html id=root><style>\
        @page { size: 400px 200px; margin: 6em }\
        html { font-size: 10vw } body { margin: 0 }\
        #a { width: 100vw }\
        </style><div id=a></div>");
    let (font_size, _, _) = root_font_and_first_page(&out);
    let ComputedLengthPercentageOrAuto::Px(width) = size_of(&out, "a").0 else {
        panic!("width")
    };
    assert!((width - 150.4).abs() < 0.01, "{width}");
    assert!((font_size - 15.04).abs() < 0.01, "{font_size}");
}
