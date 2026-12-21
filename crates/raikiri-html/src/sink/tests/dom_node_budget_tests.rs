use super::super::{OVERFLOW_HANDLE, RaikiriTreeSink, TextTarget};
use html5ever::interface::{ElementFlags, QualName, TreeSink};
use html5ever::tendril::StrTendril;
use markup5ever::{LocalName, ns};

fn element_name(local_name: &str) -> QualName {
    QualName::new(None, ns!(html), LocalName::from(local_name))
}

#[test]
fn comment_node_limit_is_charged_before_allocation() {
    let sink = RaikiriTreeSink::with_limits(None, Some(1));

    let handle = TreeSink::create_comment(&sink, StrTendril::from("comment"));

    assert_eq!(handle, OVERFLOW_HANDLE);
    assert_eq!(sink.document.borrow().node_count(), 1);
    assert_eq!(sink.dom_node_limit_error(), Some((1, 2)));
}

#[test]
fn processing_instruction_node_limit_is_charged_before_allocation() {
    let sink = RaikiriTreeSink::with_limits(None, Some(1));

    let handle = TreeSink::create_pi(&sink, StrTendril::from("target"), StrTendril::from("data"));

    assert_eq!(handle, OVERFLOW_HANDLE);
    assert_eq!(sink.document.borrow().node_count(), 1);
    assert_eq!(sink.dom_node_limit_error(), Some((1, 2)));
}

#[test]
fn template_fragment_root_uses_the_dom_node_budget() {
    let sink = RaikiriTreeSink::with_limits(None, Some(2));
    let mut flags = ElementFlags::default();
    flags.template = true;

    let template = TreeSink::create_element(&sink, element_name("template"), Vec::new(), flags);

    assert_eq!(template, 1);
    assert_eq!(sink.document.borrow().node_count(), 2);
    assert_eq!(sink.dom_node_limit_error(), Some((2, 3)));
}

#[test]
fn text_buffer_reserves_a_node_before_copying_character_data() {
    let sink = RaikiriTreeSink::with_limits(None, Some(1));

    sink.buffer_text(TextTarget::Append(0), "text");

    assert!(sink.pending_text.borrow().is_none());
    assert_eq!(sink.document.borrow().node_count(), 1);
    assert_eq!(sink.dom_node_limit_error(), Some((1, 2)));
}

#[test]
fn document_parser_stops_passing_input_once_the_budget_is_spent() {
    use html5ever::tendril::TendrilSink;

    // Every `<p>x` closes the paragraph with the bold elements in it, and the
    // text recreates all eight of them in the next one.
    let bolds: String = (0..8).map(|k| format!("<b a={k}>")).collect();
    let html = format!("<!doctype html><body><p>{bolds}{}", "<p>x".repeat(10_000));
    let mut parser =
        crate::open_elements::html_document_parser(RaikiriTreeSink::with_limits(None, Some(64)));
    parser.process(html.into());
    let sink = &parser.parser().parser().tokenizer.sink.sink;
    assert!(sink.dom_node_limit_error().is_some());
    // Only the piece of input that spent the budget reaches the tree
    // builder: at most a kilobyte of `<p>x`, not the 90,000 elements of all
    // of it.
    assert!(sink.qual_names.borrow().len() < 3_000);
}
