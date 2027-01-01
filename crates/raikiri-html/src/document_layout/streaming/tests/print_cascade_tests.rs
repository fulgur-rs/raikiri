use super::*;
use raikiri_style::{MediaContext, MediaType};

fn print_sheet() -> MediaContext {
    MediaContext::with_fractional_viewport(MediaType::Print, 793.7, 1122.5)
}

#[test]
fn candidate_limits_apply_to_both_print_viewports() {
    let resources = RenderResources::new();
    let options = Default::default();
    let mut limits = RenderLimits::default();
    limits.max_cascade_candidates_per_element = Some(64);
    for condition in ["max-width:500px", "min-width:700px"] {
        let html = format!(
            "<style>@media ({condition}) {{{}}}</style><p>x",
            "p {color:blue}".repeat(128)
        );
        let input = crate::parse(html.as_bytes(), &options).unwrap();
        assert!(matches!(
            assemble_resolved(&resources, &print_sheet(), input, &options, &limits, None),
            Err(RenderError::LimitExceeded {
                kind: LimitKind::CascadeCandidatesPerElement,
                limit: 64,
                ..
            })
        ));
    }
}

#[cfg(feature = "rendering-diagnostics")]
#[test]
fn print_walks_depend_on_media_and_viewport_reads() {
    for (css, expected) in [
        ("@layer { :where(html) { font-family: sans-serif } }", 1),
        ("@media print {p {color:blue}}", 1),
        ("@media (min-width:700px) {p {color:blue}}", 2),
        ("p {width:50vw}", 3),
    ] {
        let resources = RenderResources::new();
        let config = LayoutConfig::builder().media_context(print_sheet()).build();
        let mut record = Record::default();
        let (_, work) = crate::rendering_diagnostics::measure(|| {
            let mut stream =
                StreamingLayout::new(&resources, Default::default(), config, &mut record);
            stream
                .feed(format!("<style>{css}</style><p>x").as_bytes())
                .unwrap();
            completed(stream.finish().unwrap())
        });
        assert_eq!(work.cascade.walks, expected, "{css}");
    }
}

#[test]
fn requested_print_rules_supply_root_style_and_font_registry() {
    let resources = RenderResources::new();
    let config = LayoutConfig::builder().media_context(print_sheet()).build();
    let mut record = Record::default();
    let mut stream = StreamingLayout::new(&resources, Default::default(), config, &mut record);
    stream
        .feed(
            b"<style>@media (min-width:700px) {html {font-size:31px} \
        @font-face {font-family: wide; src:url(wide.woff)}}</style><p>x",
        )
        .unwrap();
    let document = stream
        .settings
        .cascade(stream.input.sink().snapshot(), true, None, &[], &[])
        .unwrap()
        .document;
    assert!(!document.reuse_stream_cascade);
    assert_eq!(
        document.cascade.root_element_computed().font_size.px(),
        31.0
    );
    assert!(!document.font_faces.is_empty());
}
