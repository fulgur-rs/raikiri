use super::*;

fn text(document: &Document, url: &str, name: &str, separator: Option<&str>) -> String {
    let style = CounterStyle::Named("lower-roman".into());
    let style = if separator.is_some() {
        &style
    } else {
        &CounterStyle::Decimal
    };
    target_counter_text(
        document,
        Some(url),
        name,
        separator,
        style,
        &CounterStyleRegistry::default(),
    )
}

#[test]
fn fragment_urls_name_targets() {
    assert_eq!(fragment_of("#intro"), Some("intro"));
    assert_eq!(fragment_of("#"), None);
    assert_eq!(fragment_of("other.html#intro"), None);
}

#[test]
fn references_list_target_counters_only() {
    let components = [
        ContentComponent::Literal("p. ".into()),
        ContentComponent::TargetCounter {
            url: "#a".into(),
            name: "page".into(),
            style: CounterStyle::Decimal,
        },
        ContentComponent::TargetCounter {
            url: "other.html#a".into(),
            name: "page".into(),
            style: CounterStyle::Decimal,
        },
        ContentComponent::TargetCounter {
            url: TargetUrl::Attr("href".into()),
            name: "page".into(),
            style: CounterStyle::Decimal,
        },
        ContentComponent::TargetCounters {
            url: "#b".into(),
            name: "section".into(),
            separator: ".".to_owned(),
            style: CounterStyle::Decimal,
        },
    ];
    // The document root has no `href` to read.
    let document = Document::new();
    assert_eq!(
        target_counter_references(&document, 0, &components).collect::<Vec<_>>(),
        [("a", "page"), ("b", "section")]
    );
}

#[test]
fn values_resolve_target_counters() {
    let mut document = Document::new();
    assert_eq!(text(&document, "#a", "page", None), "");
    let mut values = TargetValues::new();
    assert!(values.is_empty());
    values.insert("a", "page", vec![3]);
    values.insert("a", "section", vec![2, 4]);
    values.insert("a", "chapter", Vec::new());
    assert!(!values.is_empty());
    document.set_target_values(Some(std::sync::Arc::new(values)));
    assert_eq!(text(&document, "#a", "page", None), "3");
    assert_eq!(text(&document, "#a", "section", None), "4");
    assert_eq!(text(&document, "#a", "chapter", None), "0");
    assert_eq!(text(&document, "#b", "page", None), "");
    assert_eq!(text(&document, "#a", "section", Some(".")), "ii.iv");
    assert_eq!(text(&document, "#a", "chapter", Some(".")), "0");
    assert_eq!(text(&document, "#a", "part", None), "");
    let none = target_counter_text(
        &document,
        None,
        "page",
        None,
        &CounterStyle::Decimal,
        &CounterStyleRegistry::default(),
    );
    assert_eq!(none, "");
}
