use super::*;

use raikiri_style::{PseudoElem, StyleNodeId, build_rule_tree, cascade};
use raikiri_traits::Symbol;

#[test]
fn owned_and_compact_alt_text_keep_counter_attribute_and_empty_semantics() {
    let mut document = Document::new();
    let style = document.append_element(Some(0), "style", None::<&str>);
    document.append_text(
        style,
        "div { counter-reset: c 7 } div::before { content: 'visible' / attr(data-label) ':' counter(c); counter-increment: c 2 } div::after { content: 'visible' / '' }",
    );
    let node = document.append_element(Some(0), "div", None::<&str>);
    document.set_element_attributes(node, vec![("data-label".into(), "label".into())]);
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let computed = cascade(&document, &rules).unwrap();
    let owned = crate::target::counter_snapshots(&document, &computed).unwrap();
    let compact = crate::target::compact_counter_snapshots(&document, &computed).unwrap();
    for (pseudo, expected) in [
        (PseudoElem::Before, Some("label:9")),
        (PseudoElem::After, Some("")),
        (PseudoElem::Marker, None),
    ] {
        assert_eq!(
            generated_alt_text(&document, &computed, node, pseudo, &owned).as_deref(),
            expected
        );
        assert_eq!(
            generated_alt_text_compact(&document, &computed, node, pseudo, &compact).as_deref(),
            expected
        );
    }
}

#[test]
fn generated_ids_round_trip_and_stay_above_document_ids() {
    for element in [0, 1, 42, usize::MAX >> 4] {
        for pseudo in [
            PseudoElem::Before,
            PseudoElem::After,
            PseudoElem::Marker,
            PseudoElem::FirstLetter,
        ] {
            let id = generated_node_id(element, pseudo);
            assert!(id > usize::MAX >> 3, "{element} {pseudo:?}");
            assert_eq!(generated_origin(id), Some((element, pseudo)));
        }
    }
    assert_eq!(generated_origin(usize::MAX >> 3), None);
}

#[test]
fn generated_image_ids_round_trip_and_stay_apart_from_other_ids() {
    let largest = (usize::MAX >> (4 + IMAGE_INDEX_BITS)) >> 1;
    for element in [0, 1, 42, largest] {
        for pseudo in [PseudoElem::Before, PseudoElem::After] {
            for index in [0, 1, MAX_GENERATED_IMAGES - 1] {
                let id = generated_image_node_id(element, pseudo, index).unwrap();
                assert_eq!(generated_image_origin(id), Some((element, pseudo, index)));
                assert_eq!(generated_origin(id), Some((element, pseudo)));
                assert_ne!(id, generated_node_id(element, pseudo));
            }
            assert_eq!(
                generated_image_origin(generated_node_id(element, pseudo)),
                None
            );
        }
    }
    assert_eq!(
        generated_image_node_id(1, PseudoElem::Before, MAX_GENERATED_IMAGES),
        None
    );
    assert_eq!(generated_image_node_id(1, PseudoElem::Marker, 0), None);
    assert_eq!(
        generated_image_node_id(usize::MAX >> 4, PseudoElem::Before, 0),
        None
    );
    assert_eq!(
        generated_image_origin(generated_node_id(1, PseudoElem::Marker)),
        None
    );
    assert_eq!(generated_image_origin(42), None);
}

#[test]
fn generated_pieces_keep_images_in_place_and_text_drops_them() {
    let mut document = Document::new();
    let style = document.append_element(Some(document.root_index()), "style", None::<&str>);
    document.append_text(
        style,
        "div::before { content: 'A' url(a.png) url(b.png) 'B' } div::after { color: red }",
    );
    let element = document.append_element(Some(document.root_index()), "div", None::<&str>);
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade succeeds");
    let (_, pieces) = generated_pieces(
        &document,
        &cascade,
        element,
        PseudoElem::Before,
        &CounterSnapshots::default(),
    )
    .expect("before content");
    assert_eq!(
        pieces,
        [
            GeneratedPiece::Text("A".into()),
            GeneratedPiece::Image(0),
            GeneratedPiece::Image(1),
            GeneratedPiece::Text("B".into()),
        ]
    );
    // The text of the same content leaves the images out.
    let (_, text) = generated_text(
        &document,
        &cascade,
        element,
        PseudoElem::Before,
        &CounterSnapshots::default(),
    )
    .expect("before text");
    assert_eq!(text, "AB");
    // `::marker` content is not split into pieces, and a pseudo-element
    // without content has none.
    assert!(
        generated_pieces(
            &document,
            &cascade,
            element,
            PseudoElem::Marker,
            &CounterSnapshots::default()
        )
        .is_none()
    );
    assert!(
        cascade
            .pseudo
            .contains_key(&(StyleNodeId::new(element as u64), PseudoElem::After))
    );
    assert!(
        generated_pieces(
            &document,
            &cascade,
            element,
            PseudoElem::After,
            &CounterSnapshots::default()
        )
        .is_none()
    );
}

#[test]
fn pseudo_counter_view_matches_directive_application_without_cloning_the_map() {
    let mut document = Document::new();
    let style = document.append_element(Some(document.root_index()), "style", None::<&str>);
    document.append_text(
        style,
        "div::before { content: counters(existing, \".\"); counter-reset: existing 6 reset_only 4; counter-increment: existing 3 increment_only 2; counter-set: existing 11 set_only 9 }",
    );
    let element = document.append_element(Some(document.root_index()), "div", None::<&str>);
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade succeeds");
    let pseudo = cascade
        .pseudo
        .get(&(StyleNodeId::new(element as u64), PseudoElem::Before))
        .expect("before pseudo is computed");

    let mut base = CounterSnapshot::default();
    base.insert(Symbol::new("existing"), vec![1, 2]);
    base.insert(Symbol::new("reset_only"), vec![7]);
    base.insert(Symbol::new("increment_only"), vec![8, 9]);
    let mut expected = base.clone();
    apply_counter_directives_to_snapshot(&mut expected, pseudo);

    let view = CounterSnapshotView::new(&base, Some(pseudo));
    for name in ["existing", "reset_only", "increment_only", "set_only"] {
        let actual: Vec<_> = view.values_for(name).iter().collect();
        assert_eq!(
            actual,
            expected
                .get(&Symbol::new(name))
                .cloned()
                .unwrap_or_default()
        );
    }
}

/// The text of the `::before` pseudo-element of a `div` styled by `sheet`.
fn before_text(sheet: &str) -> String {
    let mut document = Document::new();
    let style = document.append_element(Some(document.root_index()), "style", None::<&str>);
    document.append_text(style, sheet);
    let element = document.append_element(Some(document.root_index()), "div", None::<&str>);
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade succeeds");
    let snapshots = crate::target::counter_snapshots(&document, &cascade).expect("snapshots");
    generated_text(&document, &cascade, element, PseudoElem::Before, &snapshots)
        .expect("before text")
        .1
}

#[test]
fn counter_formats_the_predefined_counter_styles() {
    // Chromium shows the same text for each style.
    assert_eq!(
        before_text(
            "div { counter-reset: c 5 } \
             div::before { content: counter(c, decimal-leading-zero) '|' counter(c, lower-alpha) \
                '|' counter(c, upper-alpha) '|' counter(c, disc) '|' counter(c, cjk-decimal) \
                '|' counter(c, lower-greek) '|' counter(c, hiragana) '|' counter(c, thai) }"
        ),
        "05|e|E|\u{2022}|\u{4e94}|\u{3b5}|\u{304a}|\u{e55}"
    );
    // The style name is matched without regard to case, and a style that
    // cannot show the value falls back as the style says.
    assert_eq!(
        before_text(
            "div { counter-reset: c 13 } \
             div::before { content: counter(c, Upper-Roman) '|' counter(c, cjk-earthly-branch) \
                '|' counter(c, upper-alpha) '|' counter(c, unknown-style) }"
        ),
        "XIII|\u{4e00}\u{4e09}|M|13"
    );
    // A value below the range of the style is shown in decimal.
    assert_eq!(
        before_text(
            "div { counter-reset: c -3 } \
             div::before { content: counter(c, decimal-leading-zero) '|' counter(c, lower-alpha) \
                '|' counter(c, lower-roman) '|' counter(c, cjk-decimal) }"
        ),
        "-3|-3|-3|-3"
    );
}

#[test]
fn counters_formats_every_value_in_the_predefined_counter_style() {
    let registry = CounterStyleRegistry::new();
    let mut snapshot = CounterSnapshot::default();
    snapshot.insert(Symbol::new("c"), vec![2, 5, 12]);
    for (style, expected) in [
        ("decimal-leading-zero", "02.05.12"),
        ("lower-alpha", "b.e.l"),
        ("upper-roman", "II.V.XII"),
        ("cjk-decimal", "\u{4e8c}.\u{4e94}.\u{4e00}\u{4e8c}"),
        ("disc", "\u{2022}.\u{2022}.\u{2022}"),
    ] {
        assert_eq!(
            format_counters_component(
                &snapshot,
                "c",
                ".",
                &CounterStyle::Named(style.into()),
                &registry
            ),
            expected,
            "{style}"
        );
    }
}

#[test]
fn an_author_counter_style_is_tried_before_the_predefined_style_of_its_name() {
    // Predefined names match without regard to case, so the author style
    // answers to every spelling of its name; other names match exactly.
    assert_eq!(
        before_text(
            "@counter-style upper-alpha { system: cyclic; symbols: '*' } \
             @counter-style custom-style { system: cyclic; symbols: '#' } \
             div { counter-reset: c 5 } \
             div::before { content: counter(c, upper-alpha) '|' counter(c, Upper-Alpha) \
                '|' counter(c, lower-alpha) '|' counter(c, custom-style) \
                '|' counter(c, Custom-Style) }"
        ),
        "*|*|e|#|5"
    );
    // A rule spelled with capitals answers to its own spelling.
    assert_eq!(
        before_text(
            "@counter-style Lower-Roman { system: cyclic; symbols: '+' } \
             div { counter-reset: c 5 } \
             div::before { content: counter(c, Lower-Roman) '|' counter(c, lower-roman) }"
        ),
        "+|v"
    );
    // A value the author style cannot show goes to its fallback, which here
    // is decimal, and not to the predefined style of the same name.
    assert_eq!(
        before_text(
            "@counter-style lower-alpha { system: alphabetic; symbols: a b; range: 1 2 } \
             div { counter-reset: c 5 } \
             div::before { content: counter(c, lower-alpha) '|' counter(c, upper-alpha) }"
        ),
        "5|E"
    );
}

#[test]
fn counters_of_a_counter_that_does_not_exist_is_zero_as_counter_is() {
    let registry = CounterStyleRegistry::new();
    let mut snapshot = CounterSnapshot::default();
    snapshot.insert(Symbol::new("outer"), vec![2, 5]);
    for style in [
        CounterStyle::Decimal,
        CounterStyle::Named("upper-roman".into()),
    ] {
        let one = format_counter_component(&snapshot, "missing", &style, &registry);
        assert_eq!(one, "0");
        assert_eq!(
            format_counters_component(&snapshot, "missing", ".", &style, &registry),
            one
        );
    }
    // A counter that exists keeps one value per nesting level.
    assert_eq!(
        format_counters_component(&snapshot, "outer", ".", &CounterStyle::Decimal, &registry),
        "2.5"
    );
}

#[test]
fn first_letter_group_ids_round_trip_and_stay_apart_from_other_ids() {
    let largest = usize::MAX >> (3 + LETTER_GROUP_BITS);
    for element in [0, 1, 42, largest] {
        assert_eq!(
            first_letter_group_id(element, 0),
            Some(generated_node_id(element, PseudoElem::FirstLetter))
        );
        let mut seen = std::collections::HashSet::new();
        for index in [1, 2, MAX_LETTER_GROUPS - 1] {
            let id = first_letter_group_id(element, index).unwrap();
            assert!(seen.insert(id));
            assert_eq!(
                generated_origin(id),
                Some((element, PseudoElem::FirstLetter))
            );
            assert_eq!(generated_image_origin(id), None);
            for pseudo in [
                PseudoElem::Before,
                PseudoElem::After,
                PseudoElem::Marker,
                PseudoElem::FirstLetter,
            ] {
                assert_ne!(id, generated_node_id(element, pseudo));
            }
        }
    }
    assert_eq!(first_letter_group_id(1, MAX_LETTER_GROUPS), None);
    assert_eq!(first_letter_group_id(largest + 1, 1), None);
}

#[test]
fn nested_auto_quotes_use_inner_fallback_glyphs() {
    let document = Document::new();
    let counters = CounterSnapshot::default();
    let registry = CounterStyleRegistry::new();
    let components = [
        ContentComponent::Quote(QuoteKeyword::OpenQuote),
        ContentComponent::Quote(QuoteKeyword::OpenQuote),
        ContentComponent::Quote(QuoteKeyword::CloseQuote),
        ContentComponent::Quote(QuoteKeyword::CloseQuote),
    ];
    assert_eq!(
        content_components_to_text_with_quotes(
            &document,
            document.root_index(),
            &components,
            &[] as &[(&str, &str)],
            true,
            &counters,
            &registry,
        ),
        Some("\u{201c}\u{2018}\u{2019}\u{201d}".to_string())
    );
}

/// The text `keywords` produce as the content of one box with `quotes`.
fn quote_text(keywords: &[QuoteKeyword], quotes: &[(&str, &str)], quotes_auto: bool) -> String {
    let document = Document::new();
    let components: Vec<_> = keywords
        .iter()
        .map(|keyword| ContentComponent::Quote(*keyword))
        .collect();
    content_components_to_text_with_quotes(
        &document,
        document.root_index(),
        &components,
        quotes,
        quotes_auto,
        &CounterSnapshot::default(),
        &CounterStyleRegistry::new(),
    )
    .expect("a non-empty content value")
}

#[test]
fn a_depth_past_the_last_explicit_pair_repeats_that_pair() {
    use QuoteKeyword::{CloseQuote as Close, OpenQuote as Open};
    let three_deep = [Open, Open, Open, Close, Close, Close];
    assert_eq!(quote_text(&three_deep, &[("<", ">")], false), "<<<>>>");
    assert_eq!(
        quote_text(&three_deep, &[("<", ">"), ("[", "]")], false),
        "<[[]]>"
    );
    // A list that is long enough is read pair by pair, not repeated.
    assert_eq!(
        quote_text(&three_deep, &[("<", ">"), ("[", "]"), ("{", "}")], false),
        "<[{}]>"
    );
}

#[test]
fn a_hidden_quote_deepens_the_nesting_past_the_last_pair() {
    use QuoteKeyword::{CloseQuote as Close, NoCloseQuote, NoOpenQuote, OpenQuote as Open};
    assert_eq!(
        quote_text(
            &[NoOpenQuote, NoOpenQuote, Open, Close, NoCloseQuote, Close],
            &[("<", ">"), ("[", "]")],
            false
        ),
        "[]>"
    );
}

#[test]
fn auto_quotes_use_the_inner_marks_at_every_depth_below_the_outermost() {
    use QuoteKeyword::{CloseQuote as Close, OpenQuote as Open};
    assert_eq!(
        quote_text(
            &[Open, Open, Open, Close, Close, Close],
            &[] as &[(&str, &str)],
            true
        ),
        "“‘‘’’”"
    );
}

#[test]
fn a_closing_quote_with_no_quote_open_inserts_nothing() {
    use QuoteKeyword::{CloseQuote as Close, NoCloseQuote, OpenQuote as Open};
    let pairs: &[(&str, &str)] = &[("<", ">"), ("[", "]")];
    assert_eq!(quote_text(&[Close], pairs, false), "");
    assert_eq!(quote_text(&[NoCloseQuote, Close], pairs, false), "");
    assert_eq!(quote_text(&[Close], &[] as &[(&str, &str)], true), "");
    // The ignored close leaves the depth at zero, so the next quote is the
    // outermost one again.
    assert_eq!(quote_text(&[Close, Open, Close, Close], pairs, false), "<>");
}

#[test]
fn quotes_none_inserts_nothing_at_any_depth() {
    use QuoteKeyword::{CloseQuote as Close, OpenQuote as Open};
    assert_eq!(
        quote_text(&[Open, Open, Close, Close], &[] as &[(&str, &str)], false),
        ""
    );
}

#[test]
fn pseudo_element_quotes_repeat_the_last_pair_and_nest_the_auto_marks() {
    let text = |quotes: &str| {
        let mut document = Document::new();
        let style = document.append_element(Some(document.root_index()), "style", None::<&str>);
        document.append_text(
            style,
            format!(
                "div::before {{ content: open-quote open-quote open-quote 'x' close-quote close-quote close-quote; {quotes} }}"
            ),
        );
        let element = document.append_element(Some(document.root_index()), "div", None::<&str>);
        document.mark_in_document_flags();
        let rules = build_rule_tree(&document);
        let cascade = cascade(&document, &rules).expect("cascade succeeds");
        generated_text(
            &document,
            &cascade,
            element,
            PseudoElem::Before,
            &CounterSnapshots::default(),
        )
        .expect("before text")
        .1
    };
    assert_eq!(text("quotes: '<' '>'"), "<<<x>>>");
    assert_eq!(text("quotes: '<' '>' '[' ']'"), "<[[x]]>");
    assert_eq!(text("quotes: auto"), "“‘‘x’’”");
    assert_eq!(text("quotes: none"), "x");
}

#[test]
fn auto_quotes_follow_the_language_around_the_element() {
    let mut document = Document::new();
    let root = document.root_index();
    let style = document.append_element(Some(root), "style", None::<&str>);
    document.append_text(
        style,
        "q::before { content: open-quote open-quote } \
         li::marker { content: open-quote 'x' close-quote }",
    );
    let body = document.append_element(Some(root), "body", None::<&str>);
    document.set_element_attributes(body, vec![("lang".into(), "de".into())]);
    let q = document.append_element(Some(body), "q", None::<&str>);
    document.set_element_attributes(q, vec![("lang".into(), "ja".into())]);
    let list = document.append_element(Some(body), "ul", None::<&str>);
    let item = document.append_element(Some(list), "li", None::<&str>);
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade succeeds");
    let snapshots = CounterSnapshots::default();
    let text = |element, pseudo| {
        generated_text(&document, &cascade, element, pseudo, &snapshots)
            .expect("generated text")
            .1
    };
    // The `q` is quoted in the German of its parent, not its own Japanese.
    assert_eq!(text(q, PseudoElem::Before), "„‚");
    assert_eq!(text(item, PseudoElem::Marker), "„x“");
}

#[test]
fn a_closing_after_closes_the_opening_before_of_its_element() {
    let mut document = Document::new();
    let style = document.append_element(Some(document.root_index()), "style", None::<&str>);
    document.append_text(
        style,
        "div::before { content: open-quote } div::after { content: close-quote }",
    );
    let element = document.append_element(Some(document.root_index()), "div", None::<&str>);
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade succeeds");
    let snapshots = crate::counter_snapshots(&document, &cascade).expect("counter snapshots");
    let text = |pseudo| {
        generated_text(&document, &cascade, element, pseudo, &snapshots)
            .expect("generated text")
            .1
    };
    assert_eq!(text(PseudoElem::Before), "“");
    // The `::before` opened a quote, so the `::after` closes the outermost
    // pair. Without the walk's depth it would find nothing open.
    assert_eq!(text(PseudoElem::After), "”");
    let alone = |pseudo| {
        generated_text(
            &document,
            &cascade,
            element,
            pseudo,
            &CounterSnapshots::default(),
        )
        .expect("generated text")
        .1
    };
    assert_eq!(alone(PseudoElem::After), "");
}

thread_local! {
    pub(super) static IMAGE_VISIBILITY_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct NoGeneratedImages;

impl raikiri_traits::ImagePixelSource for NoGeneratedImages {
    fn get_decoded(&self, _: &url::Url) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
        panic!("text-only generated content must not request an image");
    }
}

fn nested_generated_content(depth: usize, content: ContentComponent) -> (Document, CascadeResult) {
    let mut document = Document::new();
    let mut parent = document.root_index();
    let mut elements = Vec::with_capacity(depth);
    for _ in 0..depth {
        parent = document.append_element(Some(parent), "div", None::<&str>);
        elements.push(parent);
    }
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let mut cascade = cascade(&document, &rules).unwrap();
    let mut style = ComputedValues::initial();
    style.content = std::sync::Arc::new(vec![content].into());
    let style = raikiri_style::PseudoValueArc::new(style);
    for element in elements {
        cascade.pseudo.insert(
            (StyleNodeId::new(element as u64), PseudoElem::Before),
            style.clone(),
        );
    }
    (document, cascade)
}

#[test]
fn preparing_text_only_pseudos_skips_image_visibility_walks() {
    let visits: Vec<_> = [32, 64, 128]
        .into_iter()
        .map(|depth| {
            let (mut document, cascade) =
                nested_generated_content(depth, ContentComponent::Literal("x".into()));
            IMAGE_VISIBILITY_VISITS.with(|count| count.set(0));
            document.prepare_list_marker_images(&cascade, &NoGeneratedImages, None);
            IMAGE_VISIBILITY_VISITS.with(std::cell::Cell::get)
        })
        .collect();
    assert_eq!(visits, [0, 0, 0]);
}

#[test]
fn generated_window_indices_round_trip_without_losing_the_payload() {
    let mut dom = crate::Document::new();
    dom.append_element(Some(0), "p", None::<&str>);
    dom.set_window_source_ids(vec![0, 43]);
    let ids = |owner| {
        [
            owner,
            generated_node_id(owner, PseudoElem::Before),
            generated_node_id(owner, PseudoElem::After),
            generated_node_id(owner, PseudoElem::Marker),
            first_letter_group_id(owner, 0).unwrap(),
            first_letter_group_id(owner, 3).unwrap(),
            generated_image_node_id(owner, PseudoElem::After, 2).unwrap(),
        ]
    };
    for (local, source) in ids(1).into_iter().zip(ids(43)) {
        assert_eq!(dom.source_layout_index(local), Some(source));
        assert_eq!(dom.local_layout_index(source), Some(local));
        assert_eq!(dom.local_layout_index(local), None);
    }
}
