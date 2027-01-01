use super::*;

#[test]
fn initial_page_context_errors_map_to_render_errors() {
    let layout_error = map_initial_page_context_error(InitialPageContextError::Layout(
        raikiri_traits::LayoutError::Internal {
            message: "test".to_owned(),
        },
    ));
    assert!(matches!(layout_error, RenderError::Layout(_)));
    assert!(matches!(
        map_initial_page_context_error(InitialPageContextError::PageGeometryDidNotConverge {
            iterations: 3
        }),
        RenderError::PageGeometryDidNotConverge { iterations: 3 }
    ));
}

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../raikiri-dom/tests/data/text-autospace/Ahem.ttf"
));

/// A loader for documents without `@font-face` sources.
struct NoLoader;

impl FontFaceLoader for NoLoader {
    fn load(&self, _url: &str) -> Option<Vec<u8>> {
        None
    }
}

fn ahem_fonts() -> crate::RenderFonts {
    crate::FontCollectionBuilder::new()
        .font_bytes("Ahem", AHEM.to_vec())
        .build()
        .expect("fonts")
}

#[test]
fn bundled_fonts_and_the_system_layer_both_build_paragraphs_in_parallel() {
    let mut dom = raikiri_dom::Document::new();
    enable_inline_engine(
        &mut dom,
        &RenderResources::new(),
        &FontFaceRegistry::default(),
        &NoLoader,
    );
    assert!(dom.has_font_collection());
    assert!(dom.ifc_parallel_build());
    let mut dom = raikiri_dom::Document::new();
    enable_inline_engine(
        &mut dom,
        &RenderResources::new().fonts(ahem_fonts()),
        &FontFaceRegistry::default(),
        &NoLoader,
    );
    assert!(dom.has_font_collection());
    assert!(dom.ifc_parallel_build());
}

mod continuation_tests;
mod pipeline_tests;
mod viewport_tests;

#[test]
fn table_column_measurement_preserves_cancellation_limits_and_invalid_targets() {
    let resources = RenderResources::new();
    let doc = crate::parse_html_with_resources(b"<table><tr><td>x</table>".as_slice(), &resources)
        .unwrap();
    let table = doc
        .dom()
        .preorder(doc.dom().root_index())
        .find(|&id| doc.dom().get_node(id).unwrap().tag_name() == Some("table"))
        .unwrap();
    let measure = |config: &LayoutConfig, id| {
        measure_table_columns(
            &doc,
            Default::default(),
            config,
            &resources,
            None,
            &crate::cascade::build_rule_tree(&doc.uncascaded),
            id,
        )
    };
    let mut config = LayoutConfig::default();
    assert!(matches!(
        measure(&config, usize::MAX),
        Err(RenderError::Layout(
            raikiri_traits::LayoutError::Internal { .. }
        ))
    ));
    config.limits.max_document_pages = Some(0);
    assert!(matches!(
        measure(&config, table),
        Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 0,
            actual: 1
        })
    ));
    let controller = raikiri_traits::AbortController::new();
    config.signal = Some(controller.signal.clone());
    controller.abort();
    assert!(matches!(
        measure(&config, table),
        Err(RenderError::Layout(raikiri_traits::LayoutError::Aborted))
    ));
}

#[test]
fn text_consumer_values_share_one_budget_per_run() {
    let doc = crate::parse_html(
        &b"<p>a</p><p>b</p><p>c</p>"[..],
        &crate::ParseOptions::default(),
    )
    .expect("parse");
    let mut text = ConsumerTextContext::new(&doc.cascade);
    text.budget = 7;
    let components =
        raikiri_style::property::parse_consumer_text_value("\"label\"").expect("value");
    let dom = &doc.uncascaded.dom;
    let values: Vec<_> = (0..dom.node_count())
        .filter(|&id| dom.get_node(id).and_then(|node| node.tag_name()) == Some("p"))
        .map(|id| text.consumer_value(dom, id, &components))
        .collect();
    assert_eq!(
        values,
        [
            Some("label".to_owned()),
            Some("la".to_owned()),
            Some(String::new())
        ]
    );
}

#[test]
fn a_full_consumer_value_still_rejects_items_without_text_and_keeps_counters_whole() {
    let doc = crate::parse_html(&b"<p data-x=yes>a</p>"[..], &crate::ParseOptions::default())
        .expect("parse");
    let dom = &doc.uncascaded.dom;
    let p = (0..dom.node_count())
        .find(|&id| dom.get_node(id).and_then(|node| node.tag_name()) == Some("p"))
        .expect("p");
    let mut text = ConsumerTextContext::new(&doc.cascade);
    text.budget = 5;
    let parse =
        |value: &str| raikiri_style::property::parse_consumer_text_value(value).expect("value");
    // The counter does not fit after the five bytes, and is left out whole.
    assert_eq!(
        text.consumer_value(dom, p, &parse("\"abcde\" counter(c)")),
        Some("abcde".to_owned())
    );
    // The budget is used up, but an item without a text approximation
    // still rejects the value.
    assert_eq!(
        text.consumer_value(dom, p, &parse("\"x\" open-quote")),
        None
    );
    assert_eq!(
        text.consumer_value(dom, p, &parse("\"x\"")),
        Some(String::new())
    );
    text.budget = 3;
    assert_eq!(
        text.consumer_value(dom, p, &parse("attr(data-missing, \"fallback\")")),
        Some("fal".to_owned())
    );
    text.budget = 2;
    assert_eq!(
        text.consumer_value(dom, p, &parse("attr(data-x, \"fallback\")")),
        Some("ye".to_owned())
    );
    // An item that is cut or left out ends the text, so the value stays a
    // prefix: a short item after it adds nothing.
    text.budget = 4;
    assert_eq!(
        text.consumer_value(dom, p, &parse("\"abc\" \"\u{2014}\" \"1\"")),
        Some("abc".to_owned())
    );
    text.budget = 3;
    assert_eq!(
        text.consumer_value(dom, p, &parse("\"ab\" counter(c, cjk-decimal) \"x\"")),
        Some("ab".to_owned())
    );
}

#[test]
fn text_the_element_walk_leaves_out_ends_a_consumer_value() {
    let doc = crate::parse_html(
        "<p>aaa\u{2014}</p>".as_bytes(),
        &crate::ParseOptions::default(),
    )
    .expect("parse");
    let dom = &doc.uncascaded.dom;
    let p = (0..dom.node_count())
        .find(|&id| dom.get_node(id).and_then(|node| node.tag_name()) == Some("p"))
        .expect("p");
    let mut text = ConsumerTextContext::new(&doc.cascade);
    let parse =
        |value: &str| raikiri_style::property::parse_consumer_text_value(value).expect("value");
    // Four bytes are left: the walk keeps "aaa" and leaves the dash out, so
    // the literal after it adds nothing.
    text.budget = 4;
    assert_eq!(
        text.consumer_value(dom, p, &parse("content(text) \"1\"")),
        Some("aaa".to_owned())
    );
}

#[test]
fn hidden_descendants_do_not_consume_a_bookmark_text_budget() {
    let doc = crate::parse_html(
        b"<h1>A<span hidden>omit</span><b style='display:none'>omit</b><i hidden style='display:inline'>B</i><span style='visibility:hidden'>omit<b style='visibility:visible'>C</b></span>D</h1>".as_slice(),
        &crate::ParseOptions::default(),
    ).expect("parse");
    let dom = &doc.uncascaded.dom;
    let heading = (0..dom.node_count())
        .find(|&id| dom.get_node(id).and_then(|node| node.tag_name()) == Some("h1"))
        .expect("heading");
    let mut text = ConsumerTextContext::new(&doc.cascade);
    text.budget = 4;
    let value = raikiri_style::property::parse_consumer_text_value("content(text)").unwrap();
    assert_eq!(
        text.consumer_value(dom, heading, &value).as_deref(),
        Some("ABCD")
    );
}
