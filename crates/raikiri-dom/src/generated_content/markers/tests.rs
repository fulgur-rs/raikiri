use super::*;
use crate::CounterSnapshot;
use raikiri_style::property::QuoteKeyword;
use raikiri_style::{build_rule_tree, cascade};

fn list_fixture(
    first_style: &str,
    second_style: &str,
    marker_stylesheet: Option<&str>,
) -> (Document, CascadeResult, usize, usize) {
    let mut document = Document::new();
    if let Some(stylesheet) = marker_stylesheet {
        let style = document.append_element(Some(document.root_index()), "style", None::<&str>);
        document.append_text(style, stylesheet);
    }
    let first = document.append_element(Some(document.root_index()), "li", Some(first_style));
    let second = document.append_element(Some(document.root_index()), "li", Some(second_style));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    (document, cascade, first, second)
}

fn marker_render_info<'a>(
    document: &'a Document,
    cascade: &'a CascadeResult,
    node_id: usize,
) -> Option<(&'a raikiri_style::ComputedValues, String)> {
    let snapshots = crate::counter_snapshots(document, cascade).expect("counter snapshots");
    marker_render_info_with_snapshots(document, cascade, node_id, &snapshots)
}
fn generated_pseudo_content_with_snapshots<'a>(
    document: &Document,
    cascade: &'a CascadeResult,
    node_id: usize,
    pseudo: raikiri_style::PseudoElem,
    snapshots: &crate::CounterSnapshots,
) -> Option<(&'a raikiri_style::ComputedValues, String)> {
    crate::generated_content::generated_text(document, cascade, node_id, pseudo, snapshots)
}

#[test]
fn marker_display_is_computed_but_does_not_suppress_the_marker() {
    for (authored, expected) in [
        ("none", DisplayValue::None),
        ("block", DisplayValue::Block),
        ("contents", DisplayValue::Contents),
        ("inline-flex", DisplayValue::InlineFlex),
    ] {
        let sheet = format!("li::marker {{ display:{authored}; content:'M' }}");
        let (document, cascade, first, hidden) = list_fixture(
            "display:list-item;list-style:inside none",
            "display:none",
            Some(&sheet),
        );
        let marker = &cascade.pseudo[&(
            raikiri_style::StyleNodeId::new(first as u64),
            raikiri_style::PseudoElem::Marker,
        )];
        assert_eq!(marker.display, expected);
        assert!(crate::generated_content::inside_marker_in_flow(
            &cascade, first
        ));
        let (style, text) = marker_render_info(&document, &cascade, first).unwrap();
        assert_eq!(style.display, expected);
        assert_eq!(text, "M");
        assert!(!crate::generated_content::marker_is_enabled(
            &cascade, hidden
        ));
        assert!(marker_render_info(&document, &cascade, hidden).is_none());
    }
}

#[test]
fn marker_content_none_still_suppresses_an_ignored_display_declaration() {
    let (document, cascade, first, _) = list_fixture(
        "display:list-item;list-style:inside decimal",
        "display:list-item",
        Some("li::marker {display:none;content:none}"),
    );
    assert!(!crate::generated_content::marker_is_enabled(
        &cascade, first
    ));
    let (_, text) = marker_render_info(&document, &cascade, first).unwrap();
    assert!(text.is_empty());
}

#[test]
fn list_marker_text_formats_ordinals_and_styles() {
    let (mut document, cascade, first, second) =
        list_fixture("display: list-item", "display: list-item", None);
    assert_eq!(
        list_marker_text(&document, &cascade, first, &ListStyleType::Disc),
        Some("• ".to_string())
    );
    assert_eq!(
        list_marker_text(
            &document,
            &cascade,
            second,
            &ListStyleType::Named("decimal".into())
        ),
        Some("2. ".to_string())
    );
    assert_eq!(
        list_marker_text(
            &document,
            &cascade,
            second,
            &ListStyleType::Named("decimal-leading-zero".into())
        ),
        Some("02. ".to_string())
    );
    assert_eq!(
        list_marker_text(
            &document,
            &cascade,
            second,
            &ListStyleType::Named("lower-alpha".into())
        ),
        Some("b. ".to_string())
    );
    assert_eq!(
        list_marker_text(
            &document,
            &cascade,
            second,
            &ListStyleType::Named("upper-alpha".into())
        ),
        Some("B. ".to_string())
    );
    assert_eq!(
        list_marker_text(
            &document,
            &cascade,
            second,
            &ListStyleType::Named("lower-roman".into())
        ),
        Some("ii. ".to_string())
    );
    assert_eq!(
        list_marker_text(
            &document,
            &cascade,
            second,
            &ListStyleType::Named("upper-roman".into())
        ),
        Some("II. ".to_string())
    );
    assert_eq!(
        list_marker_text(
            &document,
            &cascade,
            second,
            &ListStyleType::Named("circle".into())
        ),
        Some("◦ ".to_string())
    );
    assert_eq!(
        list_marker_text(
            &document,
            &cascade,
            second,
            &ListStyleType::Named("square".into())
        ),
        Some("▪ ".to_string())
    );
    assert_eq!(
        list_marker_text(
            &document,
            &cascade,
            second,
            &ListStyleType::Named("custom-counter".into())
        ),
        Some("2. ".to_string())
    );
    assert_eq!(
        list_marker_text(
            &document,
            &cascade,
            second,
            &ListStyleType::String("§".into())
        ),
        Some("§".to_string())
    );
    assert_eq!(
        list_marker_text(&document, &cascade, second, &ListStyleType::None),
        None
    );
    // Defensive ordinal paths: the root has no parent, while a text child
    // has a parent but is not itself a list item.
    assert_eq!(
        list_item_ordinal(&document, &cascade, document.root_index()),
        1
    );
    let text = document.append_text(document.root_index(), "text");
    assert_eq!(list_item_ordinal(&document, &cascade, text), 1);
}

#[test]
fn running_element_content_is_not_resolved_as_marker_text() {
    let marker = marker_content_text(
        &[ContentComponent::Element {
            name: "header".into(),
            fetch: Default::default(),
        }],
        &[] as &[(&str, &str)],
        None,
        1,
        &CounterSnapshot::default(),
        &CounterStyleRegistry::default(),
    );
    assert_eq!(marker, Some(String::new()));
}

#[test]
fn custom_counter_styles_reach_default_and_explicit_markers() {
    let (document, cascade, first, second) = list_fixture(
        "display: list-item; list-style-type: thumbs",
        "display: list-item; list-style-type: thumbs",
        Some(
            r#"@counter-style thumbs {
                    system: cyclic;
                    symbols: "A" "B";
                    prefix: "[";
                    suffix: "] ";
                }"#,
        ),
    );
    assert_eq!(cascade.counter_styles.len(), 1);
    assert_eq!(
        list_marker_text(
            &document,
            &cascade,
            first,
            &ListStyleType::Named("thumbs".into()),
        ),
        Some("[A] ".to_string())
    );
    assert_eq!(
        list_marker_text(
            &document,
            &cascade,
            second,
            &ListStyleType::Named("thumbs".into()),
        ),
        Some("[B] ".to_string())
    );

    let explicit = vec![ContentComponent::Counter {
        name: "list-item".into(),
        style: CounterStyle::Named("thumbs".into()),
    }];
    let marker = marker_content_text(
        &explicit,
        &[] as &[(&str, &str)],
        None,
        1,
        &CounterSnapshot::default(),
        &cascade.counter_styles,
    );
    assert_eq!(marker, Some("A".to_string()));

    let (document, cascade, first, _) = list_fixture(
        "display: list-item; list-style-type: disc",
        "display: list-item",
        Some(
            r#"@counter-style thumbs {
                    system: cyclic;
                    symbols: "A" "B";
                }
                li::marker { content: counter(list-item, thumbs); }"#,
        ),
    );
    let (_, explicit_content) =
        marker_render_info(&document, &cascade, first).expect("custom marker content");
    assert_eq!(explicit_content, "A");
}

#[test]
fn marker_render_info_resolves_named_counters_from_element_scopes() {
    let mut document = Document::new();
    let style = document.append_element(Some(document.root_index()), "style", None::<&str>);
    document.append_text(
            style,
            "section { counter-reset: step 4 list-item 4 } section::before { content: counter(step) } section::after { content: counters(step, \".\") } li { display: list-item; counter-increment: step list-item; list-style: none } li::marker { counter-reset: local 1; counter-increment: local 2 fresh 3; counter-set: local 9 setfresh 4; content: counter(step) \"/\" counter(list-item) \"/\" counter(local) \"/\" counter(fresh) \"/\" counter(setfresh) }",
        );
    let section = document.append_element(Some(document.root_index()), "section", None::<&str>);
    let first = document.append_element(Some(section), "li", None::<&str>);
    let second = document.append_element(Some(section), "li", None::<&str>);
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let (_, first_content) = marker_render_info(&document, &cascade, first).expect("first marker");
    let (_, second_content) =
        marker_render_info(&document, &cascade, second).expect("second marker");
    assert_eq!(first_content, "5/5/9/3/4");
    assert_eq!(second_content, "6/6/9/3/4");
    let snapshots = crate::counter_snapshots(&document, &cascade)
        .expect("test counter snapshots stay within budget");
    let (_, before_content) = generated_pseudo_content_with_snapshots(
        &document,
        &cascade,
        section,
        raikiri_style::PseudoElem::Before,
        &snapshots,
    )
    .expect("generated before content");
    assert_eq!(before_content, "4");
    let (_, after_content) = generated_pseudo_content_with_snapshots(
        &document,
        &cascade,
        section,
        raikiri_style::PseudoElem::After,
        &snapshots,
    )
    .expect("generated after content");
    // `::after` follows both list items, so it reads their increments.
    assert_eq!(after_content, "6");
}

#[test]
fn marker_render_info_reuses_shared_list_item_counters_when_snapshots_are_missing() {
    let mut document = Document::new();
    let style = document.append_element(Some(document.root_index()), "style", None::<&str>);
    document.append_text(
        style,
        "ol { counter-reset: list-item 4 } li { display: list-item; list-style-type: decimal } li::marker { content: counter(list-item) }",
    );
    let list = document.append_element(Some(document.root_index()), "ol", None::<&str>);
    let first = document.append_element(Some(list), "li", None::<&str>);
    let second = document.append_element(Some(list), "li", Some("counter-set: list-item 18"));
    let third = document.append_element(Some(list), "li", None::<&str>);
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let empty_snapshots = CounterSnapshots::default();

    let render = |node| {
        marker_render_info_with_snapshots(&document, &cascade, node, &empty_snapshots)
            .expect("list marker")
            .1
    };

    assert_eq!(render(first), "5");
    assert_eq!(render(second), "18");
    assert_eq!(render(third), "19");
}

#[test]
fn marker_render_info_reuses_shared_quote_depth_when_snapshots_are_missing() {
    let mut document = Document::new();
    let style = document.append_element(Some(document.root_index()), "style", None::<&str>);
    document.append_text(
        style,
        "div { quotes: '<' '>' '[' ']' } div::before { content: open-quote } \
         li { display: list-item } li::marker { display:none;content: open-quote counter(list-item) close-quote }",
    );
    let host = document.append_element(Some(document.root_index()), "div", None::<&str>);
    let item = document.append_element(Some(host), "li", None::<&str>);
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let marker = |snapshots: &CounterSnapshots| {
        marker_render_info_with_snapshots(&document, &cascade, item, snapshots)
            .expect("list marker")
            .1
    };

    // The `::before` of the host opened the first quote, so the marker takes
    // the second pair, whether or not the caller's snapshots know the item.
    assert_eq!(marker(&CounterSnapshots::default()), "[1]");
    let shared = crate::counter_snapshots(&document, &cascade).expect("counter snapshots");
    assert_eq!(marker(&shared), "[1]");
}

#[test]
fn marker_display_keeps_quote_depth_for_following_generated_content() {
    use raikiri_style::PseudoElem::{After, Before};
    for (marker_rule, owner_style, expected_marker, probe_depth, closing) in [
        ("", "display:list-item", Some("["), 2, "}]>"),
        ("display:none", "display:list-item", Some("["), 2, "}]>"),
        (
            "display:none;content:none",
            "display:list-item",
            Some(""),
            1,
            "]>",
        ),
        ("display:none", "display:none", None, 1, "]>"),
    ] {
        let mut document = Document::new();
        let sheet = document.append_element(Some(document.root_index()), "style", None::<&str>);
        document.append_text(
            sheet,
            format!(
                "section {{quotes:'<' '>' '[' ']' '{{' '}}'}} \
                 section::before {{content:open-quote}} \
                 section::after {{content:close-quote close-quote close-quote}} \
                 li::marker {{content:open-quote;{marker_rule}}} \
                 aside::before,aside::after {{display:none;content:open-quote}} \
                 span::before {{content:open-quote}}"
            ),
        );
        let host = document.append_element(Some(document.root_index()), "section", None::<&str>);
        let item = document.append_element(Some(host), "li", Some(owner_style));
        document.append_element(Some(host), "aside", None::<&str>);
        let probe = document.append_element(Some(host), "span", None::<&str>);
        document.mark_in_document_flags();
        let rules = build_rule_tree(&document);
        let cascade = cascade(&document, &rules).unwrap();
        let owned = crate::counter_snapshots(&document, &cascade).unwrap();
        let compact = crate::compact_counter_snapshots(&document, &cascade).unwrap();
        assert_eq!(
            marker_render_info_with_snapshots(&document, &cascade, item, &owned)
                .map(|(_, text)| text),
            expected_marker.map(str::to_owned)
        );
        assert_eq!(
            marker_render_info_with_compact_snapshots(&document, &cascade, item, &compact)
                .map(|(_, text)| text),
            expected_marker.map(str::to_owned)
        );
        assert_eq!(owned.quote_depth(probe, Before), probe_depth);
        assert_eq!(compact.quote_depth(probe, Before), probe_depth);
        let opening = if probe_depth == 2 { "{" } else { "[" };
        for (node, pseudo, expected) in [(probe, Before, opening), (host, After, closing)] {
            assert_eq!(
                crate::generated_content::generated_text(&document, &cascade, node, pseudo, &owned)
                    .unwrap()
                    .1,
                expected
            );
            assert_eq!(
                crate::generated_content::generated_text_compact(
                    &document, &cascade, node, pseudo, &compact
                )
                .unwrap()
                .1,
                expected
            );
        }
    }
}

#[test]
fn marker_content_text_resolves_literals_counters_and_quotes() {
    let registry = CounterStyleRegistry::new();
    let components = vec![
        ContentComponent::Quote(QuoteKeyword::OpenQuote),
        ContentComponent::Literal("(".into()),
        ContentComponent::Counter {
            name: "list-item".into(),
            style: CounterStyle::Decimal,
        },
        ContentComponent::Counters {
            name: "list-item".into(),
            separator: ".".to_string(),
            style: CounterStyle::Named("upper-roman".into()),
        },
        // Named counters are resolved from the supplied scope snapshot.
        ContentComponent::Counters {
            name: "chapter".into(),
            separator: ".".to_string(),
            style: CounterStyle::Decimal,
        },
        ContentComponent::Quote(QuoteKeyword::CloseQuote),
    ];
    let mut counters = CounterSnapshot::default();
    counters.insert(raikiri_traits::Symbol::new("chapter"), vec![1, 3]);
    assert_eq!(
        marker_content_text(&components, &[("<", ">")], None, 2, &counters, &registry,),
        Some("<(2II1.3>".to_string())
    );
    let mut list_item_counters = CounterSnapshot::default();
    list_item_counters.insert(raikiri_traits::Symbol::new("list-item"), vec![1, 2]);
    // The `chapter` counter does not exist in this scope, so `counters()`
    // reads it as a single `0`, as `counter()` does.
    assert_eq!(
        marker_content_text(
            &components,
            &[] as &[(&str, &str)],
            None,
            2,
            &list_item_counters,
            &registry,
        ),
        Some("(2I.II0".to_string())
    );
    assert_eq!(
        marker_content_text(
            &[],
            &[] as &[(&str, &str)],
            Some(super::super::auto_quotes::quote_marks_for(None)),
            1,
            &CounterSnapshot::default(),
            &registry,
        ),
        None
    );
    assert_eq!(
        marker_content_text(
            &[
                ContentComponent::Quote(QuoteKeyword::OpenQuote),
                ContentComponent::Quote(QuoteKeyword::OpenQuote),
                ContentComponent::Quote(QuoteKeyword::CloseQuote),
                ContentComponent::Quote(QuoteKeyword::CloseQuote),
                ContentComponent::Quote(QuoteKeyword::NoOpenQuote),
                ContentComponent::Quote(QuoteKeyword::NoCloseQuote),
            ],
            &[] as &[(&str, &str)],
            Some(super::super::auto_quotes::quote_marks_for(None)),
            1,
            &CounterSnapshot::default(),
            &registry,
        ),
        Some("“‘’”".to_string())
    );
}

#[test]
fn marker_quotes_repeat_the_last_explicit_pair_and_nest_the_auto_marks() {
    let registry = CounterStyleRegistry::new();
    let text = |quotes: &[(&str, &str)], quotes_auto: bool| {
        let components: Vec<_> = [
            QuoteKeyword::OpenQuote,
            QuoteKeyword::OpenQuote,
            QuoteKeyword::OpenQuote,
            QuoteKeyword::CloseQuote,
            QuoteKeyword::CloseQuote,
            QuoteKeyword::CloseQuote,
        ]
        .into_iter()
        .map(ContentComponent::Quote)
        .collect();
        marker_content_text(
            &components,
            quotes,
            quotes_auto.then_some(super::super::auto_quotes::quote_marks_for(None)),
            1,
            &CounterSnapshot::default(),
            &registry,
        )
    };
    assert_eq!(text(&[("<", ">")], false), Some("<<<>>>".to_string()));
    assert_eq!(
        text(&[("<", ">"), ("[", "]")], false),
        Some("<[[]]>".to_string())
    );
    assert_eq!(text(&[], true), Some("“‘‘’’”".to_string()));
    assert_eq!(text(&[], false), Some(String::new()));
}

#[test]
fn predefined_counter_styles_make_markers_with_their_own_suffix() {
    // The texts Chromium shows for the same list items.
    let (_, cascade, _, _) = list_fixture("display: list-item", "display: list-item", None);
    let marker = |style: &str, value: i32| {
        list_marker_text_with_ordinal(&cascade, &ListStyleType::Named(style.into()), value)
            .expect("ordered marker")
    };
    for (style, value, expected) in [
        ("lower-greek", 5, "ε. "),
        ("lower-greek", 26, "αβ. "),
        ("thai", 5, "๕. "),
        ("arabic-indic", 12, "١٢. "),
        ("hebrew", 12, "יב. "),
        ("armenian", 12, "ԺԲ. "),
        ("georgian", 5, "ე. "),
        ("cjk-decimal", 12, "一二、"),
        ("cjk-decimal", 0, "〇、"),
        ("hiragana", 5, "お、"),
        ("katakana-iroha", 5, "ホ、"),
        ("cjk-earthly-branch", 5, "辰、"),
        ("cjk-earthly-branch", 26, "二六、"),
        ("japanese-informal", 12, "十二、"),
        ("japanese-formal", 5, "伍、"),
        ("simp-chinese-formal", 5, "伍、"),
        ("trad-chinese-informal", 12, "十二、"),
        ("cjk-ideographic", 5, "五、"),
        ("korean-hangul-formal", 5, "오, "),
        ("korean-hanja-informal", 12, "十二, "),
        ("ethiopic-numeric", 12, "፲፪/ "),
        // The style asked for keeps its suffix when the value falls back.
        ("cjk-earthly-branch", -3, "-3、"),
        ("lower-greek", 0, "0. "),
        ("ethiopic-numeric", -3, "-3/ "),
        ("hiragana", 0, "0、"),
        // A name is a predefined style whatever its case, and any other is decimal.
        ("Hiragana", 5, "お、"),
        ("no-such-style", 5, "5. "),
    ] {
        assert_eq!(marker(style, value), expected, "{style} at {value}");
    }
}

#[test]
fn an_author_counter_style_is_tried_before_the_predefined_marker_styles() {
    let (_, cascade, _, _) = list_fixture(
        "display: list-item",
        "display: list-item",
        Some(
            "@counter-style lower-alpha { system: cyclic; symbols: '*'; suffix: ') ' } \
             @counter-style lower-roman { system: cyclic; symbols: 'x' } \
             @counter-style custom-style { system: cyclic; symbols: '#' }",
        ),
    );
    let marker = |style: &str, value: i32| {
        list_marker_text_with_ordinal(&cascade, &ListStyleType::Named(style.into()), value)
            .expect("ordered marker")
    };
    assert_eq!(marker("lower-alpha", 3), "*) ");
    // A predefined name matches without regard to case, another name exactly.
    assert_eq!(marker("Lower-Alpha", 3), "*) ");
    assert_eq!(marker("upper-alpha", 3), "C. ");
    assert_eq!(marker("custom-style", 3), "#. ");
    assert_eq!(marker("Custom-Style", 3), "3. ");
    // The roman range of the predefined style does not limit an author style.
    assert_eq!(marker("lower-roman", 4000), "x. ");
    assert_eq!(marker("lower-roman", 0), "x. ");
}

#[test]
fn out_of_range_marker_values_fall_back_to_decimal() {
    let (_, cascade, _, _) = list_fixture(
        "display: list-item",
        "display: list-item",
        Some(
            r#"@counter-style dice {
                    system: additive;
                    additive-symbols: 2 "B", 1 "A";
                    prefix: "(";
                    suffix: ")";
                }"#,
        ),
    );
    let marker = |style: &str, value: i32| {
        list_marker_text_with_ordinal(&cascade, &ListStyleType::Named(style.into()), value)
            .expect("ordered marker")
    };
    assert_eq!(marker("decimal", -2), "-2. ");
    assert_eq!(marker("decimal-leading-zero", -3), "-3. ");
    assert_eq!(marker("decimal-leading-zero", 3), "03. ");
    assert_eq!(marker("lower-alpha", 0), "0. ");
    assert_eq!(marker("upper-alpha", 2), "B. ");
    assert_eq!(marker("lower-roman", -1), "-1. ");
    assert_eq!(marker("upper-roman", 4), "IV. ");
    assert_eq!(marker("upper-roman", 3999), "MMMCMXCIX. ");
    assert_eq!(marker("lower-roman", 4000), "4000. ");
    // The custom style keeps its own prefix and suffix around the fallback.
    assert_eq!(marker("dice", 3), "(BA)");
    assert_eq!(marker("dice", -1), "(-1)");
}
