use super::*;

mod attribute_merge_tests;
mod body_candidate_tests;
mod collect_external_stylesheet_hrefs_tests;
mod dom_node_budget_tests;
mod find_document_base_href_tests;
mod inline_stylesheet_text_tests;
mod preloaded_stylesheet_tests;
mod source_snapshot_tests;
mod stylesheet_link_tests;
mod subtree_watch_tests;

#[test]
fn parse_errors_past_the_cap_cost_no_scan_of_the_warnings() {
    // A full vector of the default cap's size, then two million more errors:
    // recounting the vector on each would take some two billion steps.
    let sink = RaikiriTreeSink::new(Some(1024));
    let start = std::time::Instant::now();
    for _ in 0..2_000_000 {
        sink.parse_error("Unexpected token".into());
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "took {elapsed:?}"
    );
    assert_eq!(sink.warnings.borrow().len(), 1024);
    assert_eq!(sink.parse_errors.get(), 1024);
}

#[test]
fn unlimited_parse_errors_are_all_counted() {
    let sink = RaikiriTreeSink::new(None);
    for _ in 0..3 {
        sink.parse_error("Unexpected token".into());
    }
    assert_eq!(sink.warnings.borrow().len(), 3);
    assert_eq!(sink.parse_errors.get(), 3);
}

#[test]
fn streaming_warnings_do_not_use_up_the_parse_error_cap() {
    let sink = RaikiriTreeSink::new(Some(2));
    sink.freeze_root_attributes();
    let attribute = Attribute {
        name: QualName::new(None, ns!(), "class".into()),
        value: "late".into(),
    };
    sink.add_attrs_if_missing(&1, vec![attribute]);
    sink.parse_error("first".into());
    sink.parse_error("second".into());
    let warnings = sink.warnings.borrow();
    let messages: Vec<&str> = warnings
        .iter()
        .filter_map(|warning| match &warning.kind {
            WarningKind::HtmlParseError { message } => Some(message.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(messages.len(), 2, "{warnings:?}");
    assert_eq!(messages[0], "first");
    assert!(messages[1].contains("suppressed"), "{messages:?}");
    assert_eq!(warnings.len(), 3);
}
