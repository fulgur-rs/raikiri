use super::*;

use smol_str::SmolStr;

#[test]
fn element_string_value_resolves_bare_content_to_element_text_value() {
    // GCPM 3 §1.1.1.1: content() / content(text) = "the string value of
    // the element, determined as if white-space: normal had been set".
    let mut doc = Document::new();
    let h1 = doc.append_element(Some(0), "h1", None::<&str>);
    doc.append_text(h1, "  Loomings   Ch.  1  ");

    let value = element_string_value(&doc, h1);
    assert_eq!(value, "Loomings Ch. 1");
}

#[test]
fn element_string_value_content_text_preserves_no_break_space() {
    // CSS Text 3 §4.1 scopes white-space:normal collapsing to space /
    // tab / segment-break, explicitly excluding U+00A0 NO-BREAK SPACE —
    // regression check against using str::split_whitespace (Unicode
    // White_Space, which would wrongly collapse/trim it too).
    let mut doc = Document::new();
    let h1 = doc.append_element(Some(0), "h1", None::<&str>);
    doc.append_text(h1, "A\u{A0}\u{A0}B");

    let value = element_string_value(&doc, h1);
    assert_eq!(value, "A\u{A0}\u{A0}B");
}

#[test]
fn element_string_value_content_text_collapses_tab_lf_and_cr() {
    // CSS Text 3 §4.1: tab (U+0009) and segment breaks (line feed
    // U+000A, per §4's HTML-DOM rule) are document white space and must
    // collapse like ordinary spaces; §4 additionally states carriage
    // return (U+000D) is "treated identically to spaces ... in all
    // respects". Pins that is_css_document_white_space still collapses
    // these three after narrowing away from split_ascii_whitespace's
    // ASCII set (which also collapsed them, plus form feed).
    let mut doc = Document::new();
    let h1 = doc.append_element(Some(0), "h1", None::<&str>);
    doc.append_text(h1, "A\t\t\u{A}\u{A}\u{D}\u{D}B");

    let value = element_string_value(&doc, h1);
    assert_eq!(value, "A B");
}

#[test]
fn element_string_value_content_text_preserves_form_feed() {
    // CSS Text 3 §4 <https://www.w3.org/TR/css-text-3/#white-space-processing>:
    // control characters other than tab/LF/CR/segment-break — form feed
    // (U+000C) included — must render as a visible glyph, not collapse
    // or trim away. Regression check against str::split_ascii_whitespace,
    // whose Rust-defined ASCII whitespace set wrongly includes U+000C.
    let mut doc = Document::new();
    let h1 = doc.append_element(Some(0), "h1", None::<&str>);
    doc.append_text(h1, "A\u{C}\u{C}B");

    let value = element_string_value(&doc, h1);
    assert_eq!(value, "A\u{C}\u{C}B");
}

#[test]
fn element_string_value_content_text_concatenates_across_descendant_elements() {
    // "String value of the element" reaches through descendant
    // elements, not just direct-child text nodes.
    let mut doc = Document::new();
    let h1 = doc.append_element(Some(0), "h1", None::<&str>);
    let em = doc.append_element(Some(h1), "em", None::<&str>);
    doc.append_text(em, "Moby");
    doc.append_text(h1, " Dick");

    let value = element_string_value(&doc, h1);
    assert_eq!(value, "Moby Dick");
}

#[test]
fn element_string_value_content_text_no_stack_overflow_on_deep_dom_and_preserves_order() {
    // element_string_value's DFS must be iterative, not recursive, so a deeply
    // nested DOM cannot exhaust the call stack — same deep-DOM
    // regression shape as
    // crate::layout::find_body_iterative_no_stack_overflow_on_deep_dom
    // and raikiri-html's parse_survives_deeply_nested_html, both of
    // which use 5000 levels. That depth was measured (locally,
    // reverting this function to its old recursive form) to *not*
    // overflow the default ~2 MiB test-thread stack for this specific
    // function — its per-frame state is small (an index, two
    // references) compared to those other walkers' recursive frames —
    // so it would not have caught the bug this test exists to check.
    // 200_000 was measured to reliably overflow the old recursive
    // form under the same default stack, giving roughly a 10x margin
    // over the empirically observed ~15_000-20_000 overflow threshold.
    //
    // Each level contributes both a text child ("t{i} ") *and* the
    // next nested element, so document order only comes out right if
    // the stack-based walk pushes children in reverse (popping them
    // back out in original order) rather than, say, descending into
    // the nested child before visiting that level's own text — a
    // single-child chain wouldn't exercise that ordering at all.
    //
    // Only the deepest levels hold words, so that the value stays under
    // the text limit and the walk has to reach the bottom of the chain.
    let mut doc = Document::new();
    let mut parent = doc.append_element(Some(0), "h1", None::<&str>);
    let root = parent;
    let depth = 200_000;
    let worded = depth - 100;
    for i in 0..depth {
        if i < worded {
            doc.append_text(parent, " ");
        } else {
            doc.append_text(parent, format!("t{i} "));
        }
        parent = doc.append_element(Some(parent), "span", None::<&str>);
    }
    // Built independently of element_string_value's own
    // whitespace-collapse pipeline, so this isn't just checking the
    // implementation against itself.
    let expected = (worded..depth)
        .map(|i| format!("t{i}"))
        .collect::<Vec<_>>()
        .join(" ");

    let value = element_string_value(&doc, root);
    assert_eq!(value, expected);
}

#[test]
fn element_string_value_content_text_skips_template_descendants() {
    // element_string_value's `is_in_document()` check must skip a
    // `<template>` element's detached contents fragment: the fragment is
    // unreachable from the Document root (the parser's shape), so the
    // walk never descends into it and the "hidden" text never leaks into
    // the resolved string. An ordinary light-DOM child appended directly
    // under the template element stays in-document instead, so the probe
    // `<p>` is placed in the contents fragment here.
    let mut doc = Document::new();
    let root = doc.append_element(Some(0), "h1", None::<&str>);
    doc.append_text(root, "before ");
    let tmpl = doc.append_element(Some(root), "template", None::<&str>);
    let frag = doc.allocate_template_fragment_root(tmpl);
    let inner = doc.append_element(Some(frag), "p", None::<&str>);
    doc.append_text(inner, "hidden");
    doc.append_text(root, " after");

    doc.mark_in_document_flags();
    assert!(doc.get_node(tmpl).unwrap().is_in_document());
    assert!(!doc.get_node(inner).unwrap().is_in_document());

    let value = element_string_value(&doc, root);
    assert_eq!(value, "before after");
}

fn index(placements: &[(u64, u32, bool)]) -> RunningIndex {
    let placements: Vec<_> = placements
        .iter()
        .map(|&(node, page, starts_page)| Placement {
            node: NodeId(node),
            page,
            starts_page,
        })
        .collect();
    let by_page = placements.is_sorted_by_key(|placement| placement.page);
    let mut index = RunningIndex::default();
    index.pools.insert(
        SmolStr::new("hdr"),
        Pool {
            placements,
            by_page,
        },
    );
    index
}

const ALL: [StringFetchMode; 4] = [
    StringFetchMode::First,
    StringFetchMode::Start,
    StringFetchMode::Last,
    StringFetchMode::FirstExcept,
];

fn selections(index: &RunningIndex, page: u32) -> Vec<Option<u64>> {
    ALL.iter()
        .map(|&fetch| index.select("hdr", fetch, page).map(|node| node.0))
        .collect()
}

#[test]
fn a_page_with_no_assignment_shows_the_entry_value_for_every_keyword() {
    let index = index(&[(1, 0, true), (2, 0, false)]);
    // Page 1 has no assignment: every keyword falls back to the last
    // element assigned on an earlier page.
    assert_eq!(selections(&index, 1), vec![Some(2); 4]);
}

#[test]
fn keywords_pick_from_the_assignments_on_the_page() {
    let index = index(&[(1, 0, true), (2, 1, false), (3, 1, false)]);
    // first, start (2 does not start page 1), last, first-except.
    assert_eq!(selections(&index, 1), vec![Some(2), Some(1), Some(3), None]);
}

#[test]
fn start_takes_an_assignment_that_starts_the_page() {
    let index = index(&[(1, 0, true), (2, 1, true), (3, 1, false)]);
    assert_eq!(
        index.select("hdr", StringFetchMode::Start, 1),
        Some(NodeId(2))
    );
}

#[test]
fn nothing_applies_before_the_first_assignment() {
    let index = index(&[(1, 2, true)]);
    assert_eq!(selections(&index, 0), vec![None; 4]);
    assert_eq!(selections(&index, 2), vec![Some(1), Some(1), Some(1), None]);
    assert_eq!(selections(&index, 3), vec![Some(1); 4]);
}

#[test]
fn unknown_names_select_nothing() {
    let index = index(&[(1, 0, true)]);
    assert_eq!(index.select("ftr", StringFetchMode::First, 0), None);
}

#[test]
fn page_search_matches_a_scan_of_the_pool() {
    let sorted = index(&[
        (1, 0, true),
        (2, 2, true),
        (3, 2, false),
        (4, 2, false),
        (5, 5, true),
    ]);
    assert!(sorted.pools["hdr"].by_page);
    let mut scanned = index(&[
        (1, 0, true),
        (2, 2, true),
        (3, 2, false),
        (4, 2, false),
        (5, 5, true),
    ]);
    scanned.pools.get_mut("hdr").expect("pool").by_page = false;
    for page in 0..7 {
        assert_eq!(selections(&sorted, page), selections(&scanned, page));
    }
    // A pool out of page order is scanned.
    let unsorted = index(&[(1, 3, true), (2, 1, true), (3, 3, false)]);
    assert!(!unsorted.pools["hdr"].by_page);
    assert_eq!(
        selections(&unsorted, 3),
        vec![Some(1), Some(1), Some(3), None]
    );
    assert_eq!(selections(&unsorted, 2), vec![Some(2); 4]);
}

/// `body > p, hdr (running), p, hdr (running)`, with the cascade and the
/// node ids of the body, the paragraphs and the running elements.
fn running_document() -> (Document, CascadeResult, [usize; 5]) {
    let mut doc = Document::new();
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(style, ".hdr { position: running(hdr) }");
    let body = doc.append_element(Some(0), "body", None::<&str>);
    let first = doc.append_element(Some(body), "p", None::<&str>);
    let head = doc.append_element(Some(body), "div", None::<&str>);
    doc.set_element_attributes(head, vec![(SmolStr::new("class"), SmolStr::new("hdr"))]);
    doc.append_text(head, "Head");
    let second = doc.append_element(Some(body), "p", None::<&str>);
    let tail = doc.append_element(Some(body), "div", None::<&str>);
    doc.set_element_attributes(tail, vec![(SmolStr::new("class"), SmolStr::new("hdr"))]);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade Ok");
    (doc, cascade, [body, first, head, second, tail])
}

#[test]
fn running_elements_take_the_page_of_the_content_around_them() {
    let (doc, cascade, [_, first, head, second, tail]) = running_document();
    let rendered = HashMap::from([(first, (0, 0)), (second, (1, 2))]);
    let index = RunningIndex::from_rendered_pages(&doc, &cascade, &rendered);
    // `head` takes the first page of the paragraph after it and starts that
    // page; `tail`, with nothing after it, takes the last page of the
    // paragraph before it, which precedes it on that page.
    assert_eq!(
        index.pools["hdr"].placements,
        [
            Placement {
                node: NodeId(head as u64),
                page: 1,
                starts_page: true,
            },
            Placement {
                node: NodeId(tail as u64),
                page: 2,
                starts_page: false,
            },
        ]
    );
    let mut nodes: Vec<_> = index.nodes().map(|node| node.0 as usize).collect();
    nodes.sort_unstable();
    assert_eq!(nodes, [head, tail]);
}

#[test]
fn a_child_that_inherits_position_is_a_running_element_of_the_same_name() {
    // `position: inherit` takes `running(hdr)` of the parent (CSS GCPM 3
    // §1.2.1), so the child joins the pool of that name after its parent in
    // document order, as it would with `running(hdr)` written out.
    let mut doc = Document::new();
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        ".hdr { position: running(hdr) } .hdr > span { position: inherit }",
    );
    let body = doc.append_element(Some(0), "body", None::<&str>);
    let first = doc.append_element(Some(body), "p", None::<&str>);
    let outer = doc.append_element(Some(body), "div", None::<&str>);
    doc.set_element_attributes(outer, vec![(SmolStr::new("class"), SmolStr::new("hdr"))]);
    let inner = doc.append_element(Some(outer), "span", None::<&str>);
    doc.append_text(inner, "Head");
    let second = doc.append_element(Some(body), "p", None::<&str>);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade Ok");
    let rendered = HashMap::from([(first, (0, 0)), (second, (1, 1))]);
    let index = RunningIndex::from_rendered_pages(&doc, &cascade, &rendered);
    let nodes: Vec<_> = index.pools["hdr"]
        .placements
        .iter()
        .map(|placement| placement.node)
        .collect();
    assert_eq!(nodes, [NodeId(outer as u64), NodeId(inner as u64)]);
}

fn string_pool(placements: &[(u64, u32, bool)]) -> Pool {
    let placements: Vec<_> = placements
        .iter()
        .map(|&(node, page, starts_page)| Placement {
            node: NodeId(node),
            page,
            starts_page,
        })
        .collect();
    let by_page = placements.is_sorted_by_key(|placement| placement.page);
    Pool {
        placements,
        by_page,
    }
}

#[test]
fn string_keywords_pick_from_the_assignments_of_the_page() {
    let mut index = RunningIndex::default();
    index.strings.insert(
        SmolStr::new("title"),
        string_pool(&[(1, 0, true), (2, 1, false), (3, 1, false)]),
    );
    let picks: Vec<_> = ALL
        .iter()
        .map(|&fetch| index.select_string("title", fetch, 1).map(|node| node.0))
        .collect();
    // first, start (2 does not start page 1), last, first-except.
    assert_eq!(picks, vec![Some(2), Some(1), Some(3), None]);
    // The assignments of a name do not select running elements, and the
    // other way round.
    assert_eq!(index.select("title", StringFetchMode::First, 1), None);
    assert_eq!(index.select_string("hdr", StringFetchMode::First, 1), None);
}

/// `body > p, h2, div.hide > h2, div.contents, h2, p`, where the second
/// `h2` and the `div.contents` set `title`, and the document's first `h2`
/// sets it twice. Returns the node ids of the first paragraph, the first
/// heading, the hidden heading, the `display: contents` element,
/// the second heading, the second paragraph and the body.
fn string_document() -> (Document, CascadeResult, [usize; 7]) {
    let mut doc = Document::new();
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        "h2 { string-set: title content(), title 'Last ' attr(id) content() } \
         .hide { display: none } \
         .contents { display: contents; string-set: title 'Contents' }",
    );
    let body = doc.append_element(Some(0), "body", None::<&str>);
    let first = doc.append_element(Some(body), "p", None::<&str>);
    let heading = doc.append_element(Some(body), "h2", None::<&str>);
    doc.set_element_attributes(heading, vec![(SmolStr::new("id"), SmolStr::new("intro"))]);
    doc.append_text(heading, "Alpha");
    let hide = doc.append_element(Some(body), "div", None::<&str>);
    doc.set_element_attributes(hide, vec![(SmolStr::new("class"), SmolStr::new("hide"))]);
    let hidden = doc.append_element(Some(hide), "h2", None::<&str>);
    let contents = doc.append_element(Some(body), "div", None::<&str>);
    doc.set_element_attributes(
        contents,
        vec![(SmolStr::new("class"), SmolStr::new("contents"))],
    );
    let unrendered = doc.append_element(Some(body), "h2", None::<&str>);
    let second = doc.append_element(Some(body), "p", None::<&str>);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade Ok");
    (
        doc,
        cascade,
        [first, heading, hidden, contents, unrendered, second, body],
    )
}

#[test]
fn string_assignments_take_the_page_where_their_element_begins() {
    let (doc, cascade, [first, heading, _, _, unrendered, second, _]) = string_document();
    // The first heading is rendered on page 1; the paragraphs on pages 0 and
    // 2. The second heading has no box fragments of its own.
    let rendered = HashMap::from([(first, (0, 0)), (heading, (1, 1)), (second, (2, 2))]);
    let index = RunningIndex::from_rendered_pages(&doc, &cascade, &rendered);
    // The heading inside the `display: none` element and the `display:
    // contents` element assign nothing. An element with no fragments takes
    // the page of the content after it. An element that sets a name twice
    // assigns it once.
    assert_eq!(
        index.strings["title"].placements,
        [
            Placement {
                node: NodeId(heading as u64),
                page: 1,
                starts_page: true,
            },
            Placement {
                node: NodeId(unrendered as u64),
                page: 2,
                starts_page: true,
            },
        ]
    );
    assert!(index.strings["title"].by_page);
    // Named strings are not running elements.
    assert_eq!(index.nodes().count(), 0);
}

#[test]
fn a_string_assignment_begins_on_the_first_page_of_its_content() {
    let (doc, cascade, [first, heading, _, _, _, second, _]) = string_document();
    // The first heading has no fragments of its own, but its text, a
    // descendant, is rendered from page 1 to 2; the paragraph before it ends
    // on page 1, so nothing starts that page.
    let text = heading + 1;
    let rendered = HashMap::from([(first, (0, 1)), (text, (1, 2)), (second, (2, 2))]);
    let index = RunningIndex::from_rendered_pages(&doc, &cascade, &rendered);
    let placements = &index.strings["title"].placements;
    assert_eq!(placements[0].node, NodeId(heading as u64));
    assert_eq!(placements[0].page, 1);
    assert!(!placements[0].starts_page);
    // With no content after it and none before it, an element is on page 0.
    let alone = HashMap::new();
    let index = RunningIndex::from_rendered_pages(&doc, &cascade, &alone);
    assert_eq!(index.strings["title"].placements[0].page, 0);
}

#[test]
fn the_text_of_a_string_assignment_is_its_last_value_for_the_name() {
    let (doc, cascade, [_, heading, hidden, ..]) = string_document();
    assert_eq!(
        string_set_text(&doc, &cascade, heading, "title")
            .map(|(text, _)| text)
            .as_deref(),
        Some("Last introAlpha")
    );
    // An element that does not set the name, or does not exist, gives nothing.
    assert!(string_set_text(&doc, &cascade, heading, "other").is_none());
    assert!(string_set_text(&doc, &cascade, usize::MAX, "title").is_none());
    // The text is the element's, whether or not it has a box, and an
    // attribute it does not have adds nothing.
    assert_eq!(
        string_set_text(&doc, &cascade, hidden, "title")
            .map(|(text, _)| text)
            .as_deref(),
        Some("Last ")
    );
}

/// A document of two chapters, each with two sections, whose headings set
/// strings from their attributes and the counters in effect at them.
fn counted_document() -> (Document, CascadeResult, [usize; 6]) {
    let mut doc = Document::new();
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        "body { counter-reset: chapter } \
         h1 { counter-increment: chapter; counter-reset: section; \
              string-set: chapter 'Chapter ' counter(chapter, upper-roman) ': ' \
                  attr(data-title, 'Untitled'), \
                  where counters(chapter, '.') '/' counter(missing) } \
         h2 { counter-increment: section; \
              string-set: where counters(chapter, '.') '/' counters(section, '-') \
                  ' ' attr(data-title) } \
         .quiet { string-set: where counter(chapter) }",
    );
    let body = doc.append_element(Some(0), "body", None::<&str>);
    let titled = doc.append_element(Some(body), "h1", None::<&str>);
    doc.set_element_attributes(
        titled,
        vec![(SmolStr::new("data-title"), SmolStr::new("Origins"))],
    );
    let first = doc.append_element(Some(body), "h2", None::<&str>);
    doc.set_element_attributes(
        first,
        vec![(SmolStr::new("data-title"), SmolStr::new("Dawn"))],
    );
    let second = doc.append_element(Some(body), "h2", None::<&str>);
    let untitled = doc.append_element(Some(body), "h1", None::<&str>);
    let third = doc.append_element(Some(body), "h2", None::<&str>);
    let quiet = doc.append_element(Some(body), "p", None::<&str>);
    doc.set_element_attributes(quiet, vec![(SmolStr::new("class"), SmolStr::new("quiet"))]);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade Ok");
    (
        doc,
        cascade,
        [titled, first, second, untitled, third, quiet],
    )
}

#[test]
fn counters_of_a_counter_that_does_not_exist_reads_zero_in_a_string_assignment() {
    let mut doc = Document::new();
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        "h1 { string-set: where '[' counters(missing, '.') ']' }",
    );
    let body = doc.append_element(Some(0), "body", None::<&str>);
    let heading = doc.append_element(Some(body), "h1", None::<&str>);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade Ok");
    assert_eq!(
        string_set_text(&doc, &cascade, heading, "where")
            .map(|(text, _)| text)
            .as_deref(),
        Some("[0]")
    );
}

#[test]
fn a_string_assignment_reads_the_attributes_and_counters_at_its_element() {
    let (doc, cascade, [titled, first, second, untitled, third, quiet]) = counted_document();
    let text = |idx, name| string_set_text(&doc, &cascade, idx, name).map(|(text, _)| text);
    // `counter()` and `counters()` read the values after the element's own
    // directives, in the style they name, and a counter that does not exist
    // reads as zero.
    assert_eq!(
        text(titled, "chapter").as_deref(),
        Some("Chapter I: Origins")
    );
    assert_eq!(text(titled, "where").as_deref(), Some("1/0"));
    assert_eq!(text(first, "where").as_deref(), Some("1/1 Dawn"));
    assert_eq!(text(second, "where").as_deref(), Some("1/2 "));
    // The fallback of `attr()` stands in for the attribute the element lacks.
    assert_eq!(
        text(untitled, "chapter").as_deref(),
        Some("Chapter II: Untitled")
    );
    assert_eq!(text(third, "where").as_deref(), Some("2/1 "));
    // An element without a counter directive reads the counters it inherits
    // from the elements before it.
    assert_eq!(text(quiet, "where").as_deref(), Some("2"));
}

#[test]
fn string_assignments_alone_build_the_index() {
    let (doc, cascade, _) = string_document();
    let index = RunningIndex::build(&doc, &cascade, [(&doc, 0)]);
    assert!(index.strings.contains_key("title"));
}

#[test]
fn a_document_without_running_elements_has_an_empty_index() {
    let mut doc = Document::new();
    doc.append_element(Some(0), "body", None::<&str>);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade Ok");
    let index = RunningIndex::build(&doc, &cascade, [(&doc, 0)]);
    assert_eq!(index.nodes().count(), 0);
}

#[test]
fn a_running_element_lays_out_alone_at_the_given_width() {
    let (doc, cascade, [body, first, head, ..]) = running_document();
    assert!(
        layout_running_element(&doc, &cascade, NodeId(first as u64), 100.0)
            .expect("layout")
            .is_none(),
        "only running elements are laid out"
    );
    let laid_out = layout_running_element(&doc, &cascade, NodeId(head as u64), 100.0)
        .expect("layout")
        .expect("running element");
    assert_eq!(laid_out.geometry.page_box.width, 100.0);
    assert_eq!(laid_out.geometry.page_box.height, laid_out.height);
    // The copy holds the element's ancestors, then the element and its text.
    assert_eq!(laid_out.source_nodes, [0, body, head, head + 1]);
    assert_eq!(laid_out.document.node_count(), laid_out.source_nodes.len());
}

#[test]
fn a_running_element_keeps_room_for_a_comparison_bottom_margin() {
    let height = |margin: &str| {
        let mut doc = Document::new();
        let style = doc.append_element(Some(0), "style", None::<&str>);
        doc.append_text(
            style,
            format!(".hdr {{ position: running(hdr); height: 10px; margin-bottom: {margin} }}"),
        );
        let body = doc.append_element(Some(0), "body", None::<&str>);
        let head = doc.append_element(Some(body), "div", None::<&str>);
        doc.set_element_attributes(head, vec![(SmolStr::new("class"), SmolStr::new("hdr"))]);
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade Ok");
        layout_running_element(&doc, &cascade, NodeId(head as u64), 200.0)
            .expect("layout")
            .expect("running element")
            .height
    };
    // The margin percentage refers to the 200px containing block.
    assert_eq!(height("max(4px, 5%)"), height("10px"));
    assert_eq!(height("min(4px, 5%)"), height("4px"));
}

#[test]
fn a_node_outside_the_document_has_an_empty_string_value() {
    let doc = Document::new();
    assert_eq!(element_string_value(&doc, 9999), "");
}

#[test]
fn negative_and_non_finite_widths_lay_out_at_zero() {
    for width in [-10.0, f32::NAN, f32::INFINITY] {
        assert_eq!(used_running_element_width(width), 0.0);
    }
    assert_eq!(used_running_element_width(12.5), 12.5);
    let (doc, cascade, [_, _, head, ..]) = running_document();
    let laid_out = layout_running_element(&doc, &cascade, NodeId(head as u64), f32::NAN)
        .expect("layout")
        .expect("running element");
    assert_eq!(laid_out.geometry.page_box.width, 0.0);
}

#[test]
fn a_running_element_too_deep_to_lay_out_is_an_error() {
    let (mut doc, _, [_, _, head, ..]) = running_document();
    let mut parent = head;
    for _ in 0..=crate::layout::MAX_LAYOUT_DEPTH {
        parent = doc.append_element(Some(parent), "div", None::<&str>);
    }
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade Ok");
    let result = layout_running_element(&doc, &cascade, NodeId(head as u64), 100.0);
    assert!(matches!(
        result,
        Err(LayoutError::TreeDepthLimitExceeded { .. })
    ));
}

mod index_tests;

#[test]
fn element_string_value_stops_at_the_text_limit() {
    let mut doc = Document::new();
    let h1 = doc.append_element(Some(0), "h1", None::<&str>);
    for _ in 0..1000 {
        doc.append_text(h1, " \u{e9}t\u{e9}  ");
    }
    let value = element_string_value(&doc, h1);
    assert!(value.len() <= MAX_GENERATED_TEXT_BYTES);
    assert!(value.len() > MAX_GENERATED_TEXT_BYTES - 8);
    assert!(value.starts_with("\u{e9}t\u{e9} \u{e9}t\u{e9}"));
    assert!(!value.ends_with(' '));
}

#[test]
fn push_capped_cuts_at_a_character_boundary() {
    let mut out = String::from("ab");
    assert!(!push_capped(&mut out, "c\u{e9}d", 4));
    assert_eq!(out, "abc");
    assert!(!push_capped(&mut out, "x", 3));
    assert_eq!(out, "abc");
    let mut out = String::new();
    assert!(push_capped(&mut out, "ab", 3));
    assert!(!push_capped(&mut out, "c", 3));
    assert_eq!(out, "abc");
}

#[test]
fn string_set_values_with_repeated_items_stop_at_the_text_limit() {
    let mut doc = Document::new();
    let h1 = doc.append_element(Some(0), "h1", None::<&str>);
    doc.append_text(h1, "x".repeat(3000));
    let components = vec![
        ContentComponent::Content {
            keyword: raikiri_style::property::ContentTextKeyword::Text,
        };
        1000
    ];
    let registry = CounterStyleRegistry::default();
    let value = string_set_value(
        &doc,
        h1,
        &components,
        &element_counters(None::<&crate::target::CompactCounterSnapshots>, h1),
        &registry,
    );
    assert!(value.1);
    assert_eq!(value.0.len(), MAX_GENERATED_TEXT_BYTES);
    assert!(value.0.chars().all(|c| c == 'x'));
}

#[test]
fn a_counter_that_does_not_fit_ends_a_string_set_value_whole() {
    let mut doc = Document::new();
    let h1 = doc.append_element(Some(0), "h1", None::<&str>);
    // `cjk-decimal` shows 0 as U+3007, three bytes, which do not fit after
    // the literal.
    let literal = "y".repeat(MAX_GENERATED_TEXT_BYTES - 2);
    let components = vec![
        ContentComponent::Literal(literal.as_str().into()),
        ContentComponent::Counter {
            name: "c".into(),
            style: raikiri_style::property::CounterStyle::Named("cjk-decimal".into()),
        },
        ContentComponent::Literal("z".into()),
    ];
    let registry = CounterStyleRegistry::default();
    let counters = element_counters(None::<&crate::target::CompactCounterSnapshots>, h1);
    let value = string_set_value(&doc, h1, &components, &counters, &registry);
    assert_eq!(value, (literal, true));
}

#[test]
fn text_the_element_walk_leaves_out_ends_a_string_set_value() {
    let mut doc = Document::new();
    let h1 = doc.append_element(Some(0), "h1", None::<&str>);
    // The three-byte dash does not fit after the first bytes, so the walk
    // leaves it out; the literal after `content()` must not fill the room.
    let long = "x".repeat(MAX_GENERATED_TEXT_BYTES - 1);
    doc.append_text(h1, format!("{long}\u{2014}"));
    assert_eq!(element_string_text(&doc, h1), (long.clone(), true));
    let components = vec![
        ContentComponent::Content {
            keyword: raikiri_style::property::ContentTextKeyword::Text,
        },
        ContentComponent::Literal("z".into()),
    ];
    let registry = CounterStyleRegistry::default();
    let counters = element_counters(None::<&crate::target::CompactCounterSnapshots>, h1);
    let value = string_set_value(&doc, h1, &components, &counters, &registry);
    assert_eq!(value, (long, true));
}

#[test]
fn confirmed_placements_preserve_page_start_but_replay_the_boundary() {
    let old = index(&[(1, 0, true), (2, 1, false), (3, 2, true)]);
    let fresh = index(&[(1, 2, true), (2, 2, true), (3, 3, false), (4, 3, true)]);
    let restored = fresh.with_confirmed_prefix(&old, 2).unwrap();
    let expected = index(&[(1, 0, true), (2, 1, false), (3, 3, false), (4, 3, true)]);
    for page in 0..5 {
        assert_eq!(selections(&restored, page), selections(&expected, page));
    }
}

#[test]
fn changed_or_noncontiguous_history_requires_full_layout() {
    let old = index(&[(1, 0, true), (2, 1, false)]);
    for fresh in [
        RunningIndex::default(),
        index(&[(1, 2, true)]),
        index(&[(2, 2, true), (1, 2, false)]),
        index(&[(1, 2, true), (2, 2, false), (3, 1, false)]),
    ] {
        assert!(fresh.with_confirmed_prefix(&old, 2).is_none());
    }
    let disjoint = index(&[(1, 2, true), (2, 1, false)]);
    assert!(old.with_confirmed_prefix(&disjoint, 2).is_none());
}

#[test]
fn a_suffix_assignment_cannot_move_onto_a_delivered_page() {
    let old = index(&[(1, 2, true)]);
    let fresh = index(&[(1, 1, true)]);
    assert!(fresh.with_confirmed_prefix(&old, 2).is_none());
}
