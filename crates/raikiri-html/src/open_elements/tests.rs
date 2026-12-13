use html5ever::driver::{ParseOpts, parse_document};
use html5ever::tendril::TendrilSink;
use raikiri_traits::{LimitKind, ParseError, RenderLimits, WarningKind};

use super::*;
use crate::{ParseOptions, RaikiriTreeSink, parse, parse_fragment_with_limits, parse_with_sink};

fn nested(tag: &str, depth: usize) -> String {
    format!("<!doctype html><body>{}x", format!("<{tag}>").repeat(depth))
}

/// The count a parse that went past the limit stopped at.
fn depth_error(result: Result<crate::UncascadedDocument, ParseError>) -> u64 {
    match result {
        Err(ParseError::LimitExceeded {
            kind: LimitKind::DomDepth,
            limit: MAX_OPEN_ELEMENTS,
            actual,
        }) => actual,
        other => panic!("expected the open-element limit, got {other:?}"),
    }
}

#[test]
fn nesting_as_deep_as_layout_accepts_still_parses() {
    let html = nested("div", 300);
    assert!(parse(html.as_bytes(), &ParseOptions::new()).is_ok());
}

#[test]
fn deep_nesting_stops_within_one_check_of_the_limit() {
    // A million nested elements followed by unmatched end tags would walk
    // the stack of open elements about 10^12 times without the limit.
    let html = format!("{}{}", nested("div", 1_000_000), "</li>".repeat(100_000));
    let actual = depth_error(parse(html.as_bytes(), &ParseOptions::new()));
    // html, body, the head element pointer and the divs; one check covers at
    // most `CHECK_BYTES` of input, five bytes per div.
    assert!(actual > MAX_OPEN_ELEMENTS);
    assert!(actual <= MAX_OPEN_ELEMENTS + u64::from(CHECK_BYTES) / 5 + 3);
}

#[test]
fn formatting_elements_on_the_stack_count_once() {
    // Each `<b>` is both on the stack and in the active formatting list:
    // distinct attributes keep the Noah's Ark clause from dropping entries.
    let bolds = |count: usize| {
        let open: String = (0..count).map(|id| format!("<b id={id}>")).collect();
        format!("<!doctype html><body>{open}x")
    };
    assert!(parse(bolds(400).as_bytes(), &ParseOptions::new()).is_ok());
    depth_error(parse(bolds(600).as_bytes(), &ParseOptions::new()));
}

#[test]
fn checks_split_the_input_between_characters() {
    // Three-byte characters put most check boundaries inside one.
    let text = "あ".repeat(2_000);
    let html = format!("<!doctype html><body><p>{text}</p>");
    let document = parse(html.as_bytes(), &ParseOptions::new()).expect("parses");
    let dom = &document.dom;
    let found = dom
        .preorder(dom.root_index())
        .filter_map(|id| dom.get_node(id).and_then(|node| node.text_content()))
        .collect::<String>();
    assert_eq!(found, text);
}

#[test]
fn every_html_entry_point_stops_at_the_limit() {
    let html = nested("div", 1_000);
    depth_error(parse_with_sink(
        html.as_bytes(),
        RaikiriTreeSink::new(None),
        &ParseOptions::new(),
    ));
    depth_error(parse_fragment_with_limits(
        "<div>".repeat(1_000).as_bytes(),
        &ParseOptions::new(),
        "div",
        "http://www.w3.org/1999/xhtml",
        false,
        &RenderLimits::default(),
        None,
    ));
}

#[test]
fn parser_errors_pass_through() {
    let mut parser = OpenElementLimit::new(parse_document(
        RaikiriTreeSink::new(None),
        ParseOpts::default(),
    ));
    parser.error(Cow::Borrowed("reported by the front end"));
    assert_eq!(parser.limit_error(), None);
    let document = parser.finish();
    assert!(document.warnings.iter().any(|warning| matches!(
        &warning.kind,
        WarningKind::HtmlParseError { message } if message == "reported by the front end"
    )));
}
