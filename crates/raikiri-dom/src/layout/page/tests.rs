use super::*;

mod page_name_performance_tests;
mod page_names_meet_tests;
mod size_containment_tests;

// ── layout_single_page driver (Task 7) ──────────────────────

fn hello_world_doc() -> (Document, raikiri_style::CascadeResult) {
    // <html><head></head><body><p style="color:red">Hi</p></body></html>
    // Equivalent to parsing (built manually instead; future umbrella integration handles raikiri-html).
    use raikiri_style::{build_rule_tree, cascade};
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let p = doc.append_element(Some(body), "p", Some("display:block;color:red"));
    let _text = doc.append_text(p, "Hi");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    (doc, cr)
}

#[test]
fn initial_page_context_errors_have_descriptive_messages() {
    let layout_error = InitialPageContextError::Layout(LayoutError::Internal {
        message: "missing body".to_owned(),
    });
    assert_eq!(
        layout_error.to_string(),
        "initial page placement failed: Layout internal error: missing body"
    );
    let geometry_error = InitialPageContextError::PageGeometryDidNotConverge { iterations: 3 };
    assert_eq!(
        geometry_error.to_string(),
        "initial page context did not converge after 3 placement passes"
    );
}

#[test]
fn find_body_returns_index_when_present() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    assert_eq!(find_body(&doc), Some(body));
}

#[test]
fn propagated_start_page_name_handles_dom_edge_cases() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let named = doc.append_element(Some(body), "section", Some("page: named"));
    let inline = doc.append_element(Some(named), "span", Some("display: inline"));
    let inline_text = doc.append_text(inline, "inline content");
    let whitespace = doc.append_text(named, "   ");
    let hidden = doc.append_element(Some(named), "div", Some("display: none"));
    let absolute = doc.append_element(Some(named), "div", Some("position: absolute"));
    let normal = doc.append_element(Some(named), "div", None::<&str>);
    let _normal_text = doc.append_text(normal, "normal content");
    let empty = doc.append_element(Some(body), "div", None::<&str>);
    let detached = doc.append_element(None, "div", None::<&str>);

    doc.mark_in_document_flags();
    crate::layout::test_support::with_ahem(&mut doc);
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");

    crate::layout::bridge::apply_computed_to_style(&mut doc, &cr).expect("bridge");
    assert_eq!(
        propagated_start_page_name(&doc, &cr, usize::MAX, None),
        (false, None)
    );
    assert_eq!(propagated_start_page_name(&doc, &cr, 0, None), (true, None));
    assert_eq!(
        propagated_start_page_name(&doc, &cr, detached, None),
        (false, None)
    );
    assert_eq!(
        propagated_start_page_name(&doc, &cr, hidden, None),
        (false, None)
    );
    assert_eq!(
        propagated_start_page_name(&doc, &cr, whitespace, Some("inherited")),
        (false, None)
    );
    assert_eq!(
        propagated_start_page_name(&doc, &cr, inline, Some("inherited")),
        (true, Some("inherited"))
    );
    assert!(matches!(
        cr.computed[absolute].position,
        PositionValue::Absolute
    ));
    assert_eq!(
        propagated_start_page_name(&doc, &cr, absolute, Some("inherited")),
        (true, Some("inherited"))
    );
    assert_eq!(
        propagated_start_page_name(&doc, &cr, inline_text, Some("inherited")),
        (true, Some("inherited"))
    );

    // An arena child can be stale while a cascade is still in use. The
    // bounds check keeps this helper defensive, and the leaf fallback
    // still reports the inherited context.
    doc.nodes[empty].children.push(cr.computed.len());
    assert_eq!(
        propagated_start_page_name(&doc, &cr, empty, Some("inherited")),
        (true, Some("inherited"))
    );

    // The normal descendant is reached after whitespace, hidden, and
    // out-of-flow children have been skipped.
    assert_eq!(
        propagated_start_page_name(&doc, &cr, named, Some("outer")),
        (true, Some("outer"))
    );
}

#[test]
fn page_border_inset_requires_page_content_box() {
    let mut declarations = std::collections::HashMap::new();
    declarations.insert(
        PropertyKey::BorderTopWidth,
        PropertyValue::BorderTopWidth(Length::Px(3.0)),
    );

    // A border-only page keeps the legacy overlay behavior.
    assert_eq!(
        page_box_side(
            &declarations,
            PropertyKey::PaddingTop,
            PropertyKey::BorderTopWidth,
            100.0
        ),
        0.0
    );

    // An explicit page margin makes the page content box distinct from
    // the border edge, so the border consumes flow space.
    declarations.insert(
        PropertyKey::MarginTop,
        PropertyValue::MarginTop(LengthOrAuto::Length(Length::Px(30.0))),
    );
    assert_eq!(
        page_box_side(
            &declarations,
            PropertyKey::PaddingTop,
            PropertyKey::BorderTopWidth,
            100.0
        ),
        3.0
    );
}

#[test]
fn page_auto_margins_preserve_negative_remainder() {
    use raikiri_style::{Origin, RuleTree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _body = doc.append_element(Some(html), "body", None::<&str>);
    let mut rules = RuleTree::empty();
    rules.add_stylesheet(
        "@page { size: 300px; width: 340px; height: 340px; margin: auto; }",
        Origin::Author,
    );
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 300.0;
    page.height = 300.0;
    let margins = page_margins(&cascade, page);
    assert_eq!(margins.left, -20.0);
    assert_eq!(margins.right, -20.0);
    assert_eq!(margins.top, -20.0);
    assert_eq!(margins.bottom, -20.0);
}

// The legacy `width`/`height` descriptors size the page area, so the page
// padding and border come out of the auto margins, not out of that area.
#[test]
fn page_auto_margins_keep_the_declared_page_area_inside_padding() {
    use raikiri_style::{Origin, RuleTree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _body = doc.append_element(Some(html), "body", None::<&str>);
    let mut rules = RuleTree::empty();
    rules.add_stylesheet(
        "@page { size: 200px; width: 100px; height: 100px; margin: auto; padding: 10px }",
        Origin::Author,
    );
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let page = raikiri_traits::PageBox::from_page_size(cascade.page.size());
    let margins = page_margins(&cascade, page);
    let insets = page_content_insets(&cascade, page);
    assert_eq!(margins.left, 40.0);
    assert_eq!(margins.top, 40.0);
    assert_eq!(insets.page_area_width(margins, page), 100.0);
    assert_eq!(insets.page_area_height(margins, page), 100.0);
}

#[test]
fn page_calc_padding_resolves_against_the_page_box() {
    use raikiri_style::{Origin, RuleTree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _body = doc.append_element(Some(html), "body", None::<&str>);
    let mut rules = RuleTree::empty();
    rules.add_stylesheet(
        "@page { size: 400px 300px; margin: 0; padding-left: calc(10% + 1em);\
         padding-top: calc(10% - 100px) }",
        Origin::Author,
    );
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let page = PageBox::from_page_size(cascade.page.size());
    let insets = page_content_insets(&cascade, page);
    // 10% of the 400px page width plus 1em (16px); the top sum is negative
    // and clamps to zero.
    assert_eq!(insets.left, 56.0);
    assert_eq!(insets.top, 0.0);
}

#[test]
fn page_geometry_helpers_delegate_to_the_page_only_variants() {
    use raikiri_style::{Origin, RuleTree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _body = doc.append_element(Some(html), "body", None::<&str>);
    let mut rules = RuleTree::empty();
    rules.add_stylesheet(
        "@page { size: 400px 300px; margin: 10% 12px auto; width: 300px; height: 200px;\
         padding: 5px; border: 2px solid black }",
        Origin::Author,
    );
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let page = PageBox::from_page_size(cascade.page.size());
    let margins = page_margins_for_page(&cascade.page, page);
    let insets = page_content_insets_for_page(&cascade.page, page);
    assert_eq!(page_margins(&cascade, page), margins);
    assert_eq!(page_content_insets(&cascade, page), insets);
    assert_eq!(margins.top, 30.0);
    assert_eq!(margins.left, 12.0);
    assert_eq!(insets.top, 7.0);
}

#[test]
fn find_body_returns_none_when_absent() {
    // Fragment equivalent: append <p> directly under the Document root, with no <body>.
    let mut doc = Document::new();
    let _p = doc.append_element(Some(0), "p", None::<&str>);
    assert_eq!(find_body(&doc), None);
}

#[test]
fn find_body_iterative_no_stack_overflow_on_deep_dom() {
    // Return None at depth 5000 without stack overflow.
    // Regression check at the same depth as cascade §deep_nesting_5000_cascade_no_overflow.
    let mut doc = Document::new();
    let mut parent = 0usize;
    for _ in 0..5000 {
        parent = doc.append_element(Some(parent), "div", None::<&str>);
    }
    assert_eq!(find_body(&doc), None);
}

#[test]
fn find_body_returns_first_body_in_document_order() {
    // For the pathological case of two <body> elements, return the first in document order
    // (html5ever should create only one, but pin the defensive contract).
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body1 = doc.append_element(Some(html), "body", None::<&str>);
    let _body2 = doc.append_element(Some(html), "body", None::<&str>);
    assert_eq!(find_body(&doc), Some(body1));
}

#[test]
fn the_icb_uses_the_page_area_inside_page_margins_and_insets() {
    use raikiri_style::{Origin, build_rule_tree, cascade};
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    doc.append_element(Some(html), "body", Some("display:block"));
    let mut rules = build_rule_tree(&doc);
    rules.add_stylesheet(
        "@page { margin:20px 10px; padding:1px 2px 3px 4px }",
        Origin::Author,
    );
    let cr = cascade(&doc, &rules).expect("cascade");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout");
    let icb = doc
        .nodes
        .initial_containing_block_key()
        .expect("page-area ICB");
    let size = doc.nodes[icb].layout.size;
    assert_eq!(size.width, PageBox::A4.width - 26.0);
    assert_eq!(size.height, PageBox::A4.height - 44.0);
}

#[test]
fn page_length_to_px_converts_absolute_units_independently_of_basis() {
    // CSS Values 4 §6.2 Absolute Lengths conversion table: every
    // absolute unit resolves to a fixed `px` multiple and must ignore
    // the percentage basis entirely (unlike `Length::Percent`).
    for basis in [0.0_f32, 100.0, 99999.0] {
        assert!((page_length_to_px(Length::Px(10.0), basis) - 10.0).abs() < 1e-4);
        assert!((page_length_to_px(Length::Pt(12.0), basis) - 16.0).abs() < 1e-3);
        assert!((page_length_to_px(Length::In(1.0), basis) - 96.0).abs() < 1e-3);
        assert!((page_length_to_px(Length::Pc(1.0), basis) - 16.0).abs() < 1e-3);
        assert!((page_length_to_px(Length::Cm(1.0), basis) - 96.0 / 2.54).abs() < 1e-3);
        assert!((page_length_to_px(Length::Mm(10.0), basis) - 96.0 / 2.54).abs() < 1e-3);
        assert!((page_length_to_px(Length::Q(1.0), basis) - 96.0 / 101.6).abs() < 1e-3);
    }
}

#[test]
fn page_length_to_px_falls_back_font_relative_units_to_the_initial_font_size() {
    // Page-context absolutization normally resolves font-relative units
    // before this consumer sees them (see the function's own doc
    // comment); every font-relative variant therefore falls back to a
    // fixed 16px (1em) initial-font-size multiple here.
    for length in [
        Length::Em(1.0),
        Length::Rem(1.0),
        Length::Ex(1.0),
        Length::Rex(1.0),
        Length::Ch(1.0),
        Length::Rch(1.0),
        Length::Ic(1.0),
        Length::Ric(1.0),
        Length::Lh(1.0),
        Length::Rlh(1.0),
    ] {
        assert!((page_length_to_px(length, 0.0) - 16.0).abs() < 1e-4);
    }
    assert!((page_length_to_px(Length::Em(0.5), 0.0) - 8.0).abs() < 1e-4);
}

#[test]
fn page_length_to_px_resolves_percent_against_the_given_basis() {
    // CSS Values 4 §5.5 Percentages: unlike the absolute/font-relative
    // arms above, `Percent` is the one variant that actually consults
    // `basis`.
    assert_eq!(page_length_to_px(Length::Percent(50.0), 200.0), 100.0);
    assert_eq!(page_length_to_px(Length::Percent(50.0), 0.0), 0.0);
}

#[test]
fn layout_single_page_hello_world_produces_body_at_page_width() {
    use raikiri_traits::PageBox;
    let (mut doc, cr) = hello_world_doc();
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    // The body layout size.width matches the A4 width (793.7008).
    let body_id = find_body(&doc).expect("body exists");
    let body_size = doc.nodes[body_id].layout.size;
    assert!(
        (body_size.width - 793.7008).abs() < 0.5,
        "body width should be A4.width (793.7008), got {}",
        body_size.width
    );
    assert!(
        body_size.height > 0.0,
        "body height should be non-zero from block layout of <p>Hi</p>, got {}",
        body_size.height
    );
}

#[test]
fn layout_single_page_can_be_called_multiple_times() {
    use raikiri_traits::PageBox;
    let (mut doc, cr) = hello_world_doc();
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("first call Ok");
    let body_id = find_body(&doc).expect("body exists");
    let first_size = doc.nodes[body_id].layout.size;

    // Second call — check that resetting per-pass state and rerunning layout
    // produce the same result (detect a silent regression from future incremental
    // optimizations).
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("second call Ok");
    let second_size = doc.nodes[body_id].layout.size;

    assert!((first_size.width - second_size.width).abs() < 0.001);
    assert!((first_size.height - second_size.height).abs() < 0.001);
}

/// Ordering check: `layout_single_page_with_resolver` must refresh flat-tree
/// membership *before* running the `<img>` pre-pass, not rely on the
/// refresh that `layout_single_page` does afterwards. The pre-pass skips
/// inert `<img>` elements by `is_in_document()`, so stale flags would
/// make it fetch a URL for an element that is never laid out or painted.
///
/// This document is deliberately left with `flags_dirty == true` (nothing
/// calls `mark_in_document_flags` between the appends and the layout
/// call), which is the state a caller that skips the parser sink is in.
#[test]
fn used_style_length_helpers_cover_used_value_forms() {
    use raikiri_style::property::CalcLengthPercentage;

    assert_eq!(
        used_style_length_percentage(LengthPercentage::length(12.0), 100.0),
        Some(12.0)
    );
    assert_eq!(
        used_style_length_percentage(LengthPercentage::percent(0.25), 100.0),
        Some(25.0)
    );
    let mut arena = Vec::new();
    let calc_ptr = crate::layout::dispatch::push_calc(
        &mut arena,
        CalcLengthPercentage {
            percent: 10.0,
            px: 2.0,
        },
        false,
    );
    // A non-negative sum that resolves below zero clamps.
    let clamped_ptr = crate::layout::dispatch::push_calc(
        &mut arena,
        CalcLengthPercentage {
            percent: 10.0,
            px: -20.0,
        },
        true,
    );
    assert_eq!(
        used_style_length_percentage(LengthPercentage::calc(clamped_ptr), 100.0),
        Some(0.0)
    );
    assert_eq!(
        used_style_length_percentage(LengthPercentage::calc(calc_ptr), 100.0),
        Some(12.0)
    );
    assert_eq!(
        used_style_length_percentage(LengthPercentage::length(f32::NAN), 100.0),
        None
    );
    assert_eq!(style_dimension_length(Dimension::length(12.0)), Some(12.0));
    assert_eq!(style_dimension_length(Dimension::percent(0.5)), None);
    assert_eq!(style_dimension_length(Dimension::auto()), None);
    assert_eq!(
        used_style_length_percentage_auto(LengthPercentageAuto::length(12.0), 100.0),
        Some(12.0)
    );
    assert_eq!(
        used_style_length_percentage_auto(LengthPercentageAuto::percent(0.25), 100.0),
        Some(25.0)
    );
    assert_eq!(
        used_style_length_percentage_auto(LengthPercentageAuto::auto(), 100.0),
        None
    );
    assert_eq!(
        used_style_length_percentage_auto(LengthPercentageAuto::calc(calc_ptr), 100.0),
        Some(12.0)
    );
    assert_eq!(
        used_computed_length_percentage_or_auto(&ComputedLengthPercentageOrAuto::Px(12.0), 100.0),
        Some(12.0)
    );
    assert_eq!(
        used_computed_length_percentage_or_auto(
            &ComputedLengthPercentageOrAuto::Percent(25.0),
            100.0
        ),
        Some(25.0)
    );
    assert_eq!(
        used_computed_length_percentage_or_auto(
            &ComputedLengthPercentageOrAuto::Calc(CalcLengthPercentage {
                percent: 25.0,
                px: 10.0,
            }),
            100.0
        ),
        Some(35.0)
    );
    assert_eq!(
        used_computed_length_percentage_or_auto(&ComputedLengthPercentageOrAuto::Auto, 100.0),
        None
    );
    assert_eq!(
        used_computed_length_percentage_or_auto(
            &ComputedLengthPercentageOrAuto::Px(f32::NAN),
            100.0
        ),
        None
    );
}

#[test]
fn first_page_name_follows_ordered_auto_grid_items() {
    use raikiri_style::{Origin, build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:grid;grid-template-columns:100px"),
    );
    doc.append_element(Some(body), "div", Some("order:1;page:wide;height:10px"));
    doc.append_element(Some(body), "div", Some("order:0;page:narrow;height:10px"));
    doc.append_element(Some(body), "div", Some("display:none;order:-1;page:wide"));
    let mut rules = build_rule_tree(&doc);
    rules.add_stylesheet(
        "@page wide { size:200px 300px; margin:5px; } \
             @page narrow { size:120px 180px; margin:12px; }",
        Origin::Author,
    );
    let cascade = cascade(&doc, &rules).expect("cascade Ok");

    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("narrow"));
}

#[test]
fn first_page_name_uses_order_in_nested_flex_before_layout() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let flex = doc.append_element(
        Some(body),
        "section",
        Some("display:flex;flex-direction:column"),
    );
    doc.append_element(Some(flex), "div", Some("display:block;order:1;page:wide"));
    doc.append_element(Some(flex), "div", Some("display:block;order:0;page:narrow"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("nested flex cascade Ok");

    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("narrow"));
}

#[test]
fn first_page_name_reads_the_body_before_a_footer_written_first() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let table = doc.append_element(Some(body), "table", Some("display:table"));
    let footer = doc.append_element(
        Some(table),
        "tfoot",
        Some("display:table-footer-group;page:footer"),
    );
    let footer_row = doc.append_element(Some(footer), "tr", Some("display:table-row"));
    doc.append_element(Some(footer_row), "td", Some("display:table-cell"));
    let group = doc.append_element(
        Some(table),
        "tbody",
        Some("display:table-row-group;page:body"),
    );
    let row = doc.append_element(Some(group), "tr", Some("display:table-row"));
    doc.append_element(Some(row), "td", Some("display:table-cell"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("table cascade Ok");

    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("body"));
}

#[test]
fn first_page_name_is_unnamed_when_generated_content_leads_the_body() {
    use crate::layout::ifc::test_support::sheet_fixture;

    // Generated content before the first box is the first content of the
    // body, which has no page name, so the box does not name the first page.
    // Even an inline `::before` of empty strings or of white space that
    // collapses away, which makes no line, puts an anonymous block before
    // the block child, as an empty inline element does: Chromium prints a
    // page of the body's own before the named box.
    for (sheet, expected) in [
        ("", Some("b")),
        (r#"body::before { content: "" }"#, None),
        (r#"body::before { content: " " }"#, None),
        (r#"body::before { content: " "; white-space: pre }"#, None),
        (r#"body::before { content: " "; display: block }"#, None),
        (r#"body::before { content: " "; padding: 1px }"#, None),
        (r#"body::before { content: "x" }"#, None),
    ] {
        let fixture = sheet_fixture(sheet, "page:b", |doc, root| {
            doc.append_text(root, "b");
        });
        assert_eq!(
            first_page_name(&fixture.doc, &fixture.cascade).as_deref(),
            expected,
            "{sheet}"
        );
    }
}

#[test]
fn first_page_name_is_the_page_of_a_box_whose_generated_content_leads() {
    use crate::layout::ifc::test_support::sheet_fixture;

    // The wrapper's generated content comes before its named child, so it is
    // the wrapper that starts the first page, on the page of the body.
    for (sheet, expected) in [
        ("", Some("b")),
        (r#"[data-wrapper]::before { content: "" }"#, None),
        (r#"[data-wrapper]::before { content: " " }"#, None),
        (
            r#"[data-wrapper]::before { content: " "; white-space: pre }"#,
            None,
        ),
        (r#"[data-wrapper]::before { content: "x" }"#, None),
    ] {
        let fixture = sheet_fixture(sheet, "", |doc, root| {
            doc.set_element_attribute(root, "data-wrapper", "")
                .expect("attribute");
            let named = doc.append_element(Some(root), "div", Some("display:block;page:b"));
            doc.append_text(named, "b");
        });
        assert_eq!(
            first_page_name(&fixture.doc, &fixture.cascade).as_deref(),
            expected,
            "{sheet}"
        );
    }
}

#[test]
fn first_page_name_reads_the_body_before_a_footer_inside_a_contents_wrapper() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let table = doc.append_element(Some(body), "table", Some("display:table"));
    let wrapper = doc.append_element(Some(table), "div", Some("display:contents"));
    let footer = doc.append_element(
        Some(wrapper),
        "tfoot",
        Some("display:table-footer-group;page:footer"),
    );
    let footer_row = doc.append_element(Some(footer), "tr", Some("display:table-row"));
    doc.append_element(Some(footer_row), "td", Some("display:table-cell"));
    let group = doc.append_element(
        Some(table),
        "tbody",
        Some("display:table-row-group;page:body"),
    );
    let row = doc.append_element(Some(group), "tr", Some("display:table-row"));
    doc.append_element(Some(row), "td", Some("display:table-cell"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("table cascade Ok");

    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("body"));
}

#[test]
fn first_page_name_takes_a_second_caption_above_the_grid_ahead_of_the_rows() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let table = doc.append_element(Some(body), "table", Some("display:table"));
    doc.append_element(
        Some(table),
        "caption",
        Some("display:table-caption;caption-side:bottom"),
    );
    let group = doc.append_element(
        Some(table),
        "tbody",
        Some("display:table-row-group;page:body"),
    );
    let row = doc.append_element(Some(group), "tr", Some("display:table-row"));
    doc.append_element(Some(row), "td", Some("display:table-cell"));
    doc.append_element(
        Some(table),
        "caption",
        Some("display:table-caption;caption-side:top;page:caption"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("table cascade Ok");

    // The caption above the grid comes first in the table's visual order
    // even though it is the second caption in source order; the caption below
    // the grid follows the rows.
    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("caption"));
}

#[test]
fn first_page_name_takes_a_caption_inside_a_contents_wrapper_as_the_first_caption() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let table = doc.append_element(Some(body), "table", Some("display:table"));
    let wrapper = doc.append_element(Some(table), "div", Some("display:contents"));
    doc.append_element(
        Some(wrapper),
        "caption",
        Some("display:table-caption;page:wrapped"),
    );
    doc.append_element(
        Some(table),
        "caption",
        Some("display:table-caption;page:caption"),
    );
    let group = doc.append_element(Some(table), "tbody", Some("display:table-row-group"));
    let row = doc.append_element(Some(group), "tr", Some("display:table-row"));
    doc.append_element(Some(row), "td", Some("display:table-cell"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("table cascade Ok");

    // Both captions have a box, and the wrapped one comes first in source
    // order, so it names the page.
    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("wrapped"));
}

#[test]
fn first_page_name_skips_a_table_column() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let table = doc.append_element(Some(body), "table", Some("display:table"));
    let footer = doc.append_element(
        Some(table),
        "tfoot",
        Some("display:table-footer-group;page:footer"),
    );
    let footer_row = doc.append_element(Some(footer), "tr", Some("display:table-row"));
    doc.append_element(Some(footer_row), "td", Some("display:table-cell"));
    doc.append_element(
        Some(table),
        "colgroup",
        Some("display:table-column-group;page:column"),
    );
    let group = doc.append_element(
        Some(table),
        "tbody",
        Some("display:table-row-group;page:body"),
    );
    let row = doc.append_element(Some(group), "tr", Some("display:table-row"));
    doc.append_element(Some(row), "td", Some("display:table-cell"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("table cascade Ok");

    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("body"));
}

#[test]
fn first_page_name_skips_a_non_rendered_table_header() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let table = doc.append_element(Some(body), "table", Some("display:table"));
    let group = doc.append_element(
        Some(table),
        "tbody",
        Some("display:table-row-group;page:body"),
    );
    let row = doc.append_element(Some(group), "tr", Some("display:table-row"));
    doc.append_element(Some(row), "td", Some("display:table-cell"));
    doc.append_element(
        Some(table),
        "template",
        Some("display:table-header-group;page:ghost"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("table cascade Ok");

    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("body"));
}

#[test]
fn first_page_name_reads_a_static_position_absolute_box() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let absolute = doc.append_element(Some(body), "div", Some("position:absolute;page:wide"));
    doc.append_element(Some(absolute), "div", Some("display:block;page:narrow"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");

    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("narrow"));
}

#[test]
fn first_page_name_keeps_the_source_order_of_an_absolute_block_before_layout() {
    use raikiri_style::{build_rule_tree, cascade};

    // Before the first layout no box is classified yet, so the block's
    // children keep their source order: its `flex-direction` does not apply.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let absolute = doc.append_element(
        Some(body),
        "div",
        Some("position:absolute;flex-direction:column-reverse"),
    );
    for page in ["first", "second"] {
        doc.append_element(
            Some(absolute),
            "p",
            Some(format!("display:block;page:{page}").as_str()),
        );
    }
    // A grid gives layout a resolved order to record.
    let grid = doc.append_element(Some(body), "div", Some("display:grid"));
    doc.append_element(Some(grid), "div", Some("height:10px"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");

    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("first"));

    // Once laid out, the box is classified as a block and keeps that order.
    layout_pages(&mut doc, &cascade, raikiri_traits::PageBox::A4).expect("pagination Ok");
    assert!(document_has_resolved_pagination_order(&doc, &cascade));
    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("first"));
}

#[test]
fn first_page_name_blockifies_a_flex_item_inside_display_contents() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let flex = doc.append_element(
        Some(body),
        "section",
        Some("display:flex;flex-direction:column"),
    );
    let contents = doc.append_element(Some(flex), "div", Some("display:contents"));
    doc.append_element(
        Some(contents),
        "div",
        Some("display:inline-block;page:narrow"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");

    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("narrow"));
}

#[test]
fn resolved_image_intrinsic_size_changes_flex_grid_column_count_and_page_order() {
    struct FixedImageResolver(f32);
    impl raikiri_traits::ReplacedResolver for FixedImageResolver {
        fn resolve(
            &self,
            _request: raikiri_traits::ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            Ok(raikiri_traits::ResolvedIntrinsic::new(
                raikiri_traits::IntrinsicBox::new(self.0, 40.0),
                raikiri_traits::ResolveDisposition::Ok,
            ))
        }
    }

    let layout_for_image_width = |image_width| {
        use raikiri_style::{build_rule_tree, cascade};

        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", None::<&str>);
        let flex = doc.append_element(Some(body), "div", Some("display:flex;width:300px"));
        let grid = doc.append_element(
                Some(flex),
                "section",
                Some("display:grid;order:0;flex:1 1 0;min-width:0;grid-template-columns:repeat(auto-fit,minmax(100px,1fr));grid-template-rows:auto auto"),
            );
        doc.append_element(
            Some(grid),
            "div",
            Some("display:block;grid-row:2;order:0;page:wide;height:10px"),
        );
        doc.append_element(
            Some(grid),
            "div",
            Some("display:block;grid-row:1;order:1;page:narrow;height:10px"),
        );
        let image = doc.append_element(Some(flex), "img", Some("order:1;flex:0 0 auto"));
        doc.set_element_attributes(
            image,
            vec![("src".into(), "https://example.test/image.png".into())],
        );
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        layout_single_page_with_resolver_and_base_url(
            &mut doc,
            &cascade,
            PageBox::A4,
            &FixedImageResolver(image_width),
            None,
        )
        .expect("layout Ok");
        (
            doc.nodes[grid].child_projection().grid_column_count,
            first_page_name(&doc, &cascade),
        )
    };

    let (small_columns, small_page) = layout_for_image_width(50.0);
    let (large_columns, large_page) = layout_for_image_width(250.0);
    assert_eq!(small_columns, 2);
    assert_eq!(small_page.as_deref(), Some("wide"));
    assert_eq!(large_columns, 1);
    assert_eq!(large_page.as_deref(), Some("narrow"));
}

#[test]
fn first_page_name_ignores_resolved_order_from_an_older_cascade() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let flex = doc.append_element(
        Some(body),
        "section",
        Some("display:flex;flex-direction:column"),
    );
    let wide = doc.append_element(Some(flex), "div", Some("display:block;order:1;page:wide"));
    let narrow = doc.append_element(Some(flex), "div", Some("display:block;order:0;page:narrow"));
    doc.mark_in_document_flags();
    let old_rules = build_rule_tree(&doc);
    let old_cascade = cascade(&doc, &old_rules).expect("initial cascade Ok");
    layout_single_page(&mut doc, &old_cascade, PageBox::A4).expect("initial layout Ok");
    assert!(!doc.layout_dirty);
    assert!(document_has_resolved_pagination_order(&doc, &old_cascade));
    assert_eq!(doc.nodes[flex].layout_children(), &[narrow, wide]);

    doc.nodes[wide].data.as_element_mut().unwrap().inline_style =
        Some("display:block;order:-1;page:wide".into());
    let new_rules = build_rule_tree(&doc);
    let new_cascade = cascade(&doc, &new_rules).expect("updated cascade Ok");
    assert_eq!(old_cascade.computed[wide].order, 1);
    assert_eq!(new_cascade.computed[wide].order, -1);
    assert!(!document_has_resolved_pagination_order(&doc, &new_cascade));

    assert_eq!(first_page_name(&doc, &new_cascade).as_deref(), Some("wide"));
}

#[test]
fn first_page_name_ignores_resolved_grid_rows_from_an_older_cascade() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "section",
        Some("display:grid;grid-template-columns:100%;grid-template-rows:auto auto"),
    );
    let wide = doc.append_element(
        Some(grid),
        "div",
        Some("display:block;grid-row:2;order:0;page:wide"),
    );
    let narrow = doc.append_element(
        Some(grid),
        "div",
        Some("display:block;grid-row:1;order:0;page:narrow"),
    );
    doc.mark_in_document_flags();
    let old_rules = build_rule_tree(&doc);
    let old_cascade = cascade(&doc, &old_rules).expect("initial cascade Ok");
    layout_single_page(&mut doc, &old_cascade, PageBox::A4).expect("initial layout Ok");
    assert!(document_has_resolved_pagination_order(&doc, &old_cascade));
    assert_eq!(
        first_page_name(&doc, &old_cascade).as_deref(),
        Some("narrow")
    );

    doc.nodes[wide].data.as_element_mut().unwrap().inline_style =
        Some("display:block;grid-row:1;order:0;page:wide".into());
    doc.nodes[narrow]
        .data
        .as_element_mut()
        .unwrap()
        .inline_style = Some("display:block;grid-row:2;order:0;page:narrow".into());
    let new_rules = build_rule_tree(&doc);
    let new_cascade = cascade(&doc, &new_rules).expect("updated cascade Ok");
    assert_ne!(old_cascade.generation(), new_cascade.generation());
    assert_eq!(
        old_cascade.computed[wide].grid_row_start,
        raikiri_style::property::GridLineValue::Line(2)
    );
    assert_eq!(
        old_cascade.computed[narrow].grid_row_start,
        raikiri_style::property::GridLineValue::Line(1)
    );
    assert_eq!(
        new_cascade.computed[wide].grid_row_start,
        raikiri_style::property::GridLineValue::Line(1)
    );
    assert_eq!(
        new_cascade.computed[narrow].grid_row_start,
        raikiri_style::property::GridLineValue::Line(2)
    );
    assert_eq!(
        old_cascade.computed[wide].order,
        new_cascade.computed[wide].order
    );
    assert_eq!(
        old_cascade.computed[narrow].order,
        new_cascade.computed[narrow].order
    );
    assert!(!document_has_resolved_pagination_order(&doc, &new_cascade));

    assert_eq!(first_page_name(&doc, &new_cascade).as_deref(), Some("wide"));

    layout_single_page(&mut doc, &new_cascade, PageBox::A4).expect("updated layout Ok");
    assert!(document_has_resolved_pagination_order(&doc, &new_cascade));
    assert_eq!(first_page_name(&doc, &new_cascade).as_deref(), Some("wide"));
}

#[test]
fn first_page_name_follows_order_and_column_reverse_for_flex_children() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut normal_doc = Document::new();
    let html = normal_doc.append_element(Some(0), "html", None::<&str>);
    let body = normal_doc.append_element(
        Some(html),
        "body",
        Some("display:flex;flex-direction:column"),
    );
    normal_doc.append_element(Some(body), "div", Some("order:1;page:wide"));
    normal_doc.append_element(Some(body), "div", Some("order:0;page:narrow"));
    let rules = build_rule_tree(&normal_doc);
    let normal_cascade = cascade(&normal_doc, &rules).expect("normal flex cascade Ok");
    assert_eq!(
        first_page_name(&normal_doc, &normal_cascade).as_deref(),
        Some("narrow")
    );

    let mut reverse_doc = Document::new();
    let html = reverse_doc.append_element(Some(0), "html", None::<&str>);
    let body = reverse_doc.append_element(
        Some(html),
        "body",
        Some("display:flex;flex-direction:column-reverse"),
    );
    reverse_doc.append_element(Some(body), "div", Some("order:0;page:wide"));
    reverse_doc.append_element(Some(body), "div", Some("order:1;page:narrow"));
    let rules = build_rule_tree(&reverse_doc);
    let reverse_cascade = cascade(&reverse_doc, &rules).expect("reverse flex cascade Ok");
    assert_eq!(
        first_page_name(&reverse_doc, &reverse_cascade).as_deref(),
        Some("narrow")
    );
}

#[test]
fn layout_pages_orders_implicit_and_repeated_single_column_grids() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    for grid_style in [
        "display:grid",
        "display:grid;grid-template-columns:repeat(1,40px)",
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some(grid_style));
        doc.append_element(
            Some(body),
            "div",
            Some("display:block;grid-column:1;order:1;page:wide;height:10px"),
        );
        doc.append_element(
            Some(body),
            "div",
            Some("display:block;grid-column:1;order:0;page:narrow;height:10px"),
        );
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("narrow"));

        let slices = layout_pages(&mut doc, &cascade, PageBox::A4).expect("pagination Ok");
        assert_eq!(doc.nodes[body].child_projection().grid_column_count, 1);
        assert_eq!(slices.len(), 2);
        assert_eq!(slices[0].page_name.as_deref(), Some("narrow"));
        assert_eq!(slices[1].page_name.as_deref(), Some("wide"));
    }
}

#[test]
fn initial_page_child_order_keeps_explicit_grid_columns_in_source_order() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:grid;grid-template-columns:100px 100px"),
    );
    let second_column = doc.append_element(
        Some(body),
        "div",
        Some("order:0;grid-column:2;page:wide;height:10px"),
    );
    let first_column = doc.append_element(
        Some(body),
        "div",
        Some("order:1;grid-column:1;page:narrow;height:10px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");

    assert_eq!(
        initial_page_child_order(&doc, &cascade, body),
        vec![second_column, first_column]
    );
}

#[test]
fn grid_pagination_item_filter_matches_in_flow_boxes_and_text() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let static_box = doc.append_element(Some(body), "div", None::<&str>);
    let relative_box = doc.append_element(Some(body), "div", Some("position:relative"));
    let hidden_box = doc.append_element(Some(body), "div", Some("display:none"));
    let absolute_box = doc.append_element(Some(body), "div", Some("position:absolute"));
    let text = doc.append_text(body, "content");
    let whitespace = doc.append_text(body, "   ");
    let comment = doc.append_comment(Some(body), "not a grid item");
    crate::layout::test_support::with_ahem(&mut doc);
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    crate::layout::bridge::apply_computed_to_style(&mut doc, &cascade).expect("bridge");

    assert!(is_in_flow_grid_item_for_pagination(&doc, static_box));
    assert!(is_in_flow_grid_item_for_pagination(&doc, relative_box));
    assert!(!is_in_flow_grid_item_for_pagination(&doc, hidden_box));
    assert!(!is_in_flow_grid_item_for_pagination(&doc, absolute_box));
    assert!(is_in_flow_grid_item_for_pagination(&doc, text));
    assert!(!is_in_flow_grid_item_for_pagination(&doc, whitespace));
    assert!(!is_in_flow_grid_item_for_pagination(&doc, comment));
}

#[test]
fn pagination_child_order_falls_back_when_grid_row_details_are_incomplete() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;grid-template-columns:100px"),
    );
    let later = doc.append_element(Some(grid), "div", Some("order:1;height:10px"));
    let earlier = doc.append_element(Some(grid), "div", Some("order:0;height:10px"));
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    assert_eq!(doc.nodes[grid].child_projection().grid_column_count, 1);
    doc.nodes[grid].child_projection_mut().grid_item_row_starts = Vec::new().into_boxed_slice();

    assert_eq!(
        pagination_child_order(&doc, &cascade, grid),
        vec![earlier, later]
    );
}

#[test]
fn pagination_child_order_orders_grid_items_inside_contents_wrappers_by_row() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;grid-template-columns:100px"),
    );
    let wrapper = doc.append_element(Some(grid), "div", Some("display:contents"));
    let second = doc.append_element(Some(wrapper), "div", Some("grid-row:2;height:10px"));
    let first = doc.append_element(Some(wrapper), "div", Some("grid-row:1;height:10px"));
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    assert_eq!(doc.nodes[grid].child_projection().grid_column_count, 1);

    // The wrapper generates no box: its children are the grid items, in
    // resolved row order.
    assert_eq!(
        pagination_child_order(&doc, &cascade, grid),
        vec![first, second]
    );
}

#[test]
fn stretched_column_flex_image_keeps_the_known_cross_size() {
    use raikiri_style::{build_rule_tree, cascade};
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column;width:800px"),
    );
    let image = doc.append_element(Some(flex), "img", Some("display:inline-block"));
    if let crate::node::NodeData::Element(element) = &mut doc.nodes[image].data {
        let mut intrinsic = raikiri_traits::IntrinsicBox::new(300.0, 150.0);
        intrinsic.aspect_ratio = Some(2.0);
        element.image_intrinsic_size = Some(intrinsic);
    }
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    layout_single_page(&mut doc, &cascade, PageBox::A4).unwrap();
    assert_eq!(
        doc.nodes[image].layout.size,
        Size {
            width: 800.0,
            height: 400.0
        }
    );
}

#[test]
fn ratio_only_inline_svg_uses_the_containing_width() {
    use raikiri_style::{build_rule_tree, cascade};
    for (container_width, svg_style, expected_width, expected_height) in [
        (800.0, "display:inline", 800.0, 400.0),
        (200.0, "display:inline", 200.0, 100.0),
        (800.0, "display:inline;width:80px", 80.0, 40.0),
        (800.0, "display:inline;width:80px;padding:10px", 100.0, 60.0),
        (
            800.0,
            "display:inline;width:80px;border:10px solid",
            100.0,
            60.0,
        ),
        (800.0, "display:inline;height:40px", 80.0, 40.0),
        (800.0, "display:inline;width:80px;height:30px", 80.0, 30.0),
        (800.0, "display:inline;max-width:200px", 200.0, 100.0),
        (
            800.0,
            "display:inline;width:calc(100% - 20px)",
            780.0,
            390.0,
        ),
        (
            800.0,
            "display:block;width:800px;height:100px",
            800.0,
            100.0,
        ),
        (800.0, "display:block;max-height:100px", 200.0, 100.0),
        (
            800.0,
            "display:block;width:800px;max-height:100px",
            800.0,
            100.0,
        ),
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("display:block"));
        let container_style = format!("display:block;width:{container_width}px");
        let container = doc.append_element(Some(body), "section", Some(&container_style));
        doc.append_text(container, "\n");
        let svg = doc.append_element(Some(container), "svg", Some(svg_style));
        doc.set_element_namespace(svg, Some("http://www.w3.org/2000/svg".into()));
        doc.set_element_attributes(svg, vec![("viewBox".into(), "0 0 1000 500".into())]);
        let rect = doc.append_element(Some(svg), "rect", Some("width:9999px;height:9999px"));
        doc.set_element_namespace(rect, Some("http://www.w3.org/2000/svg".into()));
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).unwrap();
        let mut page = PageBox::new();
        page.width = 800.0;
        layout_single_page(&mut doc, &cascade, page).unwrap();
        assert_eq!(
            doc.nodes[svg].layout.size,
            Size {
                width: expected_width,
                height: expected_height
            }
        );
    }
}

#[test]
fn an_inline_svg_with_content_takes_its_attribute_size_in_a_paragraph() {
    // An <svg> root is a replaced element whatever its content: its children
    // are drawn by the SVG renderer, and its box takes the size its width and
    // height attributes give (here 10x10), like an <svg> without children.
    use raikiri_style::{build_rule_tree, cascade};
    for (svg_style, with_content, expected) in [
        ("display:inline", true, (10.0, 10.0)),
        ("display:inline", false, (10.0, 10.0)),
        // Attribute dimensions are independent SVG presentation hints.
        ("display:inline;width:30px", true, (30.0, 10.0)),
        // An explicitly automatic axis still uses the intrinsic ratio.
        ("display:inline;width:30px;height:auto", true, (30.0, 30.0)),
        ("display:inline;width:auto;height:30px", true, (30.0, 30.0)),
        ("display:inline;width:30px;height:20px", true, (30.0, 20.0)),
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(Some(html), "body", Some("display:block"));
        let paragraph = doc.append_element(Some(body), "p", Some("display:block"));
        doc.append_text(paragraph, "aa");
        let svg = doc.append_element(Some(paragraph), "svg", Some(svg_style));
        doc.set_element_namespace(svg, Some("http://www.w3.org/2000/svg".into()));
        doc.set_element_attributes(
            svg,
            vec![
                ("width".into(), "10".into()),
                ("height".into(), "10".into()),
            ],
        );
        if with_content {
            let rect = doc.append_element(Some(svg), "rect", None::<&str>);
            doc.set_element_namespace(rect, Some("http://www.w3.org/2000/svg".into()));
        }
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).unwrap();
        layout_single_page(&mut doc, &cascade, PageBox::A4).unwrap();
        let size = doc.nodes[svg].layout.size;
        assert_eq!(
            (size.width, size.height),
            expected,
            "{svg_style} content:{with_content}"
        );
    }
}

#[test]
fn ratio_only_svg_intrinsic_probes_and_calc_width_are_measured() {
    use crate::layout::protocol::{
        AvailableSpace, LayoutInput, NodeId, RequestedAxis, RunMode, SizingMode,
    };
    use raikiri_layout_geometry::Size;
    use raikiri_style::{build_rule_tree, cascade};
    let mut doc = Document::new();
    let svg = doc.append_element(
        Some(0),
        "svg",
        Some("display:block;width:calc(100% - 20px)"),
    );
    doc.set_element_namespace(svg, Some("http://www.w3.org/2000/svg".into()));
    doc.set_element_attributes(svg, vec![("viewBox".into(), "0 0 1000 500".into())]);
    doc.mark_in_document_flags();
    crate::image_resolve::resolve_inline_svg_intrinsic_sizes(&mut doc);
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    crate::layout::apply_computed_to_style(&mut doc, &cascade).expect("styles");
    for (sizing_mode, width, expected) in [
        (
            SizingMode::InherentSize,
            AvailableSpace::Definite(800.0),
            Size {
                width: 780.0,
                height: 390.0,
            },
        ),
        (
            SizingMode::ContentSize,
            AvailableSpace::MaxContent,
            Size {
                width: 300.0,
                height: 150.0,
            },
        ),
        (
            SizingMode::ContentSize,
            AvailableSpace::MinContent,
            Size::ZERO,
        ),
    ] {
        let output = {
            let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
            session.compute_child_layout(
                NodeId::from(svg),
                LayoutInput {
                    run_mode: RunMode::ComputeSize,
                    sizing_mode,
                    axis: RequestedAxis::Both,
                    parent_size: Size {
                        width: Some(800.0),
                        height: Some(600.0),
                    },
                    available_space: Size {
                        width,
                        height: AvailableSpace::MaxContent,
                    },
                    ..LayoutInput::HIDDEN
                },
            )
        };
        assert_eq!(output.size, expected);
    }
}

/// Lay out a body with `body_style` holding one empty block child and an
/// absolutely positioned child, returning the page content width and the
/// body and block layouts plus the absolute child's page-coordinate origin.
fn lay_out_body_with_children(body_style: &str) -> (f32, BoxLayout, BoxLayout, Point<f32>) {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some(body_style));
    let flow = doc.append_element(Some(body), "div", Some("display:block;height:10px"));
    let abs = doc.append_element(
        Some(body),
        "div",
        Some("display:block;position:absolute;top:50px;width:10px;height:10px"),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let content_width = page_margins(&cr, PageBox::A4).content_width(PageBox::A4);
    (
        content_width,
        doc.nodes[body].layout,
        doc.nodes[flow].layout,
        doc.layout_origin_of(abs)
            .expect("absolute child has a layout origin"),
    )
}

#[test]
fn body_inline_margins_place_and_narrow_the_body_content() {
    let (width, body, flow, abs) = lay_out_body_with_children("display:block;margin:0 10px 0 30px");
    assert_eq!(body.location.x + flow.location.x, 30.0);
    assert_eq!(flow.size.width, width - 40.0);
    // The static position of an out-of-flow child starts at the same edge.
    assert_eq!(abs.x, 30.0);
    assert_eq!(body.size.width, width - 40.0);
    assert_eq!((body.padding.left, body.padding.right), (0.0, 0.0));
    assert_eq!((body.margin.left, body.margin.right), (30.0, 10.0));
}

#[test]
fn body_inline_margins_add_to_padding_and_resolve_percentages() {
    let (width, body, flow, _) =
        lay_out_body_with_children("display:block;margin:0 10%;padding:0 5px 0 2px");
    let margin = width * 0.1;
    assert!((body.location.x + flow.location.x - (margin + 2.0)).abs() < 1e-3);
    assert!((flow.size.width - (width - 2.0 * margin - 7.0)).abs() < 1e-3);
}

#[test]
fn content_box_body_border_box_excludes_its_inline_margins() {
    let (width, body, flow, _) =
        lay_out_body_with_children("display:block;margin:0 20px;border:0 solid;border-width:0 3px");
    assert_eq!(body.size.width, width - 40.0);
    assert_eq!(body.location.x + flow.location.x, 23.0);
    assert_eq!(flow.size.width, width - 46.0);
}

#[test]
fn body_inline_auto_and_negative_margins_follow_the_block_width_equation() {
    let (width, _, flow, _) =
        lay_out_body_with_children("display:block;margin-left:auto;margin-right:-20px");
    assert_eq!(flow.location.x, 0.0);
    assert_eq!(flow.size.width, width + 20.0);
}

#[test]
fn border_box_body_takes_its_inline_margins_out_of_the_content_box() {
    let (width, body, flow, _) =
        lay_out_body_with_children("display:block;box-sizing:border-box;margin:0 20px");
    assert_eq!(body.size.width, width - 40.0);
    assert_eq!(body.location.x + flow.location.x, 20.0);
    assert_eq!(flow.size.width, width - 40.0);
}

#[test]
fn body_inline_margins_keep_absolute_offsets_against_the_page() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0 20px"));
    let abs = doc.append_element(
        Some(body),
        "div",
        Some("display:block;position:absolute;right:0;width:50%;height:10px"),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let width = page_margins(&cr, PageBox::A4).content_width(PageBox::A4);
    let layout = doc.nodes[abs].layout;
    assert_eq!(layout.size.width, width / 2.0);
    assert_eq!(doc.layout_origin_of(abs).unwrap().x, width / 2.0);
}

#[test]
fn the_first_layout_breaks_the_lines_of_the_placement_probes_paragraphs() {
    use raikiri_style::{build_rule_tree, cascade};
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:flex"));
    let item = doc.append_element(
        Some(body),
        "div",
        Some("display:block;page:chapter;font-family:Ahem;font-size:10px"),
    );
    doc.append_text(item, "aa bb cc");
    doc.mark_in_document_flags();
    doc.set_font_collection_with_limits(
        crate::layout::ifc::test_support::ahem_fonts(),
        shodo::limits::Limits::default(),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    let page_box = PageBox::default();
    let mut probes = 0;
    let mut context = resolve_initial_page_context(
        &doc,
        None,
        cascade,
        page_box,
        InitialPageProbeResources::new(None, None),
        |_, cascade| {
            probes += 1;
            (cascade.page.clone(), page_box)
        },
    )
    .expect("context");
    // The probe found the named first page and probed it again.
    assert_eq!(probes, 1);
    assert_eq!(context.page_name.as_deref(), Some("chapter"));
    context.give_paragraphs_to(&mut doc);
    layout_single_page(&mut doc, &context.cascade, page_box).expect("layout");
    assert_eq!(doc.ifc_last_build(), Some(crate::IfcBuildMode::Retained));
    // The given paragraphs served that one layout.
    layout_single_page(&mut doc, &context.cascade, page_box).expect("layout");
    assert_ne!(doc.ifc_last_build(), Some(crate::IfcBuildMode::Retained));
}

#[test]
fn a_placement_probe_cannot_restore_text_with_an_old_target_counter() {
    let targets = |page| {
        let mut values = crate::TargetValues::new();
        values.insert("ref", "page", vec![page]);
        std::sync::Arc::new(values)
    };
    for (page, text, reused) in [
        (Some(13), "page13", false),
        (None, "page", false),
        (Some(2), "page2", true),
    ] {
        let fixture = crate::layout::ifc::test_support::sheet_fixture(
            "body {display:flex !important} div::after {content:target-counter('#ref', page)}",
            "page:chapter",
            |doc, root| {
                doc.append_text(root, "page");
            },
        );
        let mut doc = fixture.doc;
        doc.set_font_collection(crate::layout::ifc::test_support::ahem_fonts());
        doc.set_target_values(Some(targets(2)));
        let cascade = fixture.cascade;
        let page_box = PageBox::default();
        let mut context = resolve_initial_page_context(
            &doc,
            None,
            cascade,
            page_box,
            InitialPageProbeResources::new(None, None),
            |_, cascade| (cascade.page.clone(), page_box),
        )
        .unwrap();
        assert!(context.paragraphs.is_some());
        doc.set_target_values(page.map(targets));
        context.give_paragraphs_to(&mut doc);
        layout_single_page(&mut doc, &context.cascade, page_box).unwrap();
        let root = doc.nodes[fixture.root].ifc.as_ref().unwrap();
        assert_eq!(root.paragraph.text(), text);
        assert_eq!(
            doc.ifc_last_build() == Some(crate::IfcBuildMode::Retained),
            reused
        );
    }
}

#[test]
fn layout_with_a_base_url_records_it_as_the_document_base_url() {
    struct NoImages;
    impl raikiri_traits::ReplacedResolver for NoImages {
        fn resolve(
            &self,
            _request: raikiri_traits::ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            unreachable!("the document has no images")
        }
    }
    let (mut doc, cascade) = hello_world_doc();
    let base = url::Url::parse("https://example.test/dir/page.html").unwrap();
    layout_single_page_with_resolver_and_base_url(
        &mut doc,
        &cascade,
        PageBox::A4,
        &NoImages,
        Some(&base),
    )
    .expect("layout Ok");
    assert_eq!(doc.base_url(), Some(&base));
    // A layout without a base keeps the one the document has.
    layout_single_page_with_resolver_and_base_url(&mut doc, &cascade, PageBox::A4, &NoImages, None)
        .expect("layout Ok");
    assert_eq!(doc.base_url(), Some(&base));
}

#[test]
fn find_body_takes_a_frameset_only_as_a_child_of_the_root_element() {
    // A frameset document: the frameset child of `html` is the body element.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let frameset = doc.append_element(Some(html), "frameset", None::<&str>);
    doc.mark_in_document_flags();
    assert_eq!(find_body(&doc), Some(frameset));

    // A frameset elsewhere, ahead of the real body, is not the body element.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let head = doc.append_element(Some(html), "head", None::<&str>);
    let _stray = doc.append_element(Some(head), "frameset", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    doc.mark_in_document_flags();
    assert_eq!(find_body(&doc), Some(body));

    // A foreign `frameset` child of `html` is not the body element either.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let svg = doc.append_element(Some(html), "frameset", None::<&str>);
    doc.nodes[svg].data.as_element_mut().unwrap().namespace =
        Some("http://www.w3.org/2000/svg".into());
    let body = doc.append_element(Some(html), "body", None::<&str>);
    doc.mark_in_document_flags();
    assert_eq!(find_body(&doc), Some(body));
}

#[test]
fn page_sizing_comparisons_resolve_against_paper_before_auto_margin_distribution() {
    use raikiri_style::{Origin, RuleTree, cascade};
    for (source, width) in [
        ("min(30px, calc(10px + 5%))", 30.0),
        ("max(10px, 5%)", 25.0),
        ("clamp(5px, calc(10px + 5%), 20px)", 20.0),
        ("min(-10px, 5%)", 0.0),
        ("calc(min(-10px, 5%) + 20px)", 10.0),
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        doc.append_element(Some(html), "body", None::<&str>);
        let mut rules = RuleTree::empty();
        rules.add_stylesheet(
            &format!(
                "@page {{size:500px 400px; width:{source}; height:max(10px, 5%); margin:auto}}"
            ),
            Origin::Author,
        );
        let cascade = cascade(&doc, &rules).unwrap();
        let mut page = raikiri_traits::PageBox::new();
        page.width = 500.0;
        page.height = 400.0;
        let margins = page_margins(&cascade, page);
        assert_eq!(margins.left, (500.0 - width) / 2.0, "{source}");
        assert_eq!(margins.right, (500.0 - width) / 2.0, "{source}");
        assert_eq!(margins.top, 190.0, "{source}");
        assert_eq!(margins.bottom, 190.0, "{source}");
    }
}

#[test]
fn page_calc_margin_sanitization_and_comparison_overflow_keep_geometry_finite() {
    for (percent, px, expected) in [
        (5.0, 10.0, 20.0),
        (f32::NAN, 10.0, 10.0),
        (5.0, f32::NAN, 10.0),
    ] {
        let value = LengthOrAuto::Calc(CalcLengthPercentage { percent, px });
        assert_eq!(page_margin_length(&value, 200.0), expected);
    }
    let mut doc = Document::new();
    doc.append_element(Some(0), "html", None::<&str>);
    let mut rules = raikiri_style::RuleTree::empty();
    rules.add_stylesheet(
        "@page {width:max(3e38px,calc(3e38px + 3e38px + 5%))}",
        raikiri_style::Origin::Author,
    );
    let cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    assert!(matches!(
        cascade.page.declarations().get(&PropertyKey::Width),
        Some(PropertyValue::Width(LengthOrAuto::Math(_)))
    ));
    assert_eq!(
        page_dimension(cascade.page.declarations(), PropertyKey::Width, 500.0),
        None
    );
}

#[test]
fn page_comparison_margins_resolve_against_their_page_axis() {
    let mut doc = Document::new();
    doc.append_element(Some(0), "html", None::<&str>);
    let mut rules = raikiri_style::RuleTree::empty();
    rules.add_stylesheet(
        "@page {size:500px 400px; margin:2cm; margin:max(10px, 5%) min(30px, 10%) clamp(1px, 1%, 3px) max(1cm, 1%)}",
        raikiri_style::Origin::Author,
    );
    let cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    let mut page = raikiri_traits::PageBox::new();
    page.width = 500.0;
    page.height = 400.0;
    let margins = page_margins(&cascade, page);
    assert_eq!(margins.top, 20.0);
    assert_eq!(margins.right, 30.0);
    assert_eq!(margins.bottom, 3.0);
    assert!(
        (margins.left - 96.0 / 2.54).abs() < 1e-3,
        "{}",
        margins.left
    );
}

#[test]
fn resolved_grid_row_ranges_are_discarded_when_order_or_tree_changes() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    for reorder in [true, false] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", None::<&str>);
        let grid = doc.append_element(
            Some(body),
            "div",
            Some("display:grid;grid-template-columns:50px 50px"),
        );
        let first = doc.append_element(Some(grid), "div", Some("height:10px"));
        doc.append_element(Some(grid), "div", Some("height:20px"));
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade");
        layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout");
        assert_eq!(doc.nodes[grid].child_projection().grid_item_rows.len(), 2);
        if reorder {
            // A new bridge writes order before rebuilding its child view.
            doc.nodes[first].order = 1;
        } else {
            doc.append_element(Some(grid), "div", Some("height:30px"));
        }
        refresh_order_modified_children(&mut doc, &cascade);
        assert!(doc.nodes[grid].child_projection().grid_item_rows.is_empty());
        assert!(
            doc.nodes[grid]
                .child_projection()
                .grid_item_row_starts
                .is_empty()
        );
    }
}

#[test]
fn first_page_name_skips_preserved_white_space_among_table_parts_before_layout() {
    use raikiri_style::{build_rule_tree, cascade};

    // Before layout the nodes keep their default display, so the parent of
    // the white space is read from the cascade: a table, where white space
    // renders nothing, whatever the style.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("white-space:pre"));
    let table = doc.append_element(Some(body), "table", Some("display:table"));
    doc.append_text(table, "\n");
    let group = doc.append_element(Some(table), "tbody", Some("display:table-row-group"));
    let row = doc.append_element(Some(group), "tr", Some("display:table-row"));
    let cell = doc.append_element(Some(row), "td", Some("display:table-cell;page:a"));
    doc.append_text(cell, "A");
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("table cascade Ok");

    assert_eq!(first_page_name(&doc, &cascade).as_deref(), Some("a"));
}

#[test]
fn page_comparison_padding_resolves_against_the_page_box() {
    use raikiri_style::{Origin, RuleTree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _body = doc.append_element(Some(html), "body", None::<&str>);
    let mut rules = RuleTree::empty();
    rules.add_stylesheet(
        "@page { size: 400px 300px; margin: 0; padding-left: max(1em, 10%);\
         padding-top: min(-3px, 10%); padding-right: clamp(1px, 1%, 3px);\
         padding-bottom: calc(max(3e38px, 1%) + 3e38px) }",
        Origin::Author,
    );
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let page = PageBox::from_page_size(cascade.page.size());
    let insets = page_content_insets(&cascade, page);
    // 10% of the 400px page width beats 1em; the negative top clamps to
    // zero; 1% of 400px is clamped to 3px.
    assert_eq!(insets.left, 40.0);
    assert_eq!(insets.top, 0.0);
    assert_eq!(insets.right, 3.0);
    // An overflowing result counts as zero.
    assert_eq!(insets.bottom, 0.0);
}
