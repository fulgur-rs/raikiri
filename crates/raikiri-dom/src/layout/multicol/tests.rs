mod rebreak_context_tests;

use super::*;
use crate::layout::test_support::{cascaded, with_bridged_session, with_resumed_session};
use crate::node::FormattingContext;

/// Bridge the computed styles of `doc`, as layout does before it queries them.
fn bridged(doc: &mut Document) -> raikiri_style::CascadeResult {
    let rules = raikiri_style::build_rule_tree(doc);
    let cascade = raikiri_style::cascade(doc, &rules).expect("cascade Ok");
    apply_computed_to_style(doc, &cascade).expect("styles");
    cascade
}

#[test]
fn single_paragraph_balance_preserves_child_decoration_and_constraint_guards() {
    // A laid-out multicol container with one paragraph, whose boxes carry
    // `parent_css` and `child_css`.
    let laid_out = |parent_css: &str, child_css: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some(
                format!("display:block;width:100px;column-count:2;column-gap:20px;{parent_css}")
                    .as_str(),
            ),
        );
        let child = doc.append_element(
            Some(parent),
            "p",
            Some(format!("display:block;margin:0;{child_css}").as_str()),
        );
        doc.append_text(child, "text");
        layout_nested_flex_float_fixture(&mut doc);
        (doc, child)
    };
    let balances = |parent_css: &str, child_css: &str| {
        let (mut doc, child) = laid_out(parent_css, child_css);
        with_resumed_session(&mut doc, |session| {
            can_balance_single_paragraph(session, child)
        })
    };
    assert!(balances("", ""));
    // A height, a minimum height or a maximum height on the paragraph keeps
    // it whole.
    assert!(!balances("", "height:80px"));
    assert!(!balances("", "min-height:80px"));
    assert!(!balances("", "max-height:80px"));

    let (mut doc, child) = laid_out("", "");
    doc.nodes[child].break_inside = raikiri_style::property::BreakInside::Avoid;
    assert!(!with_resumed_session(&mut doc, |session| {
        can_balance_single_paragraph(session, child)
    }));
    doc.nodes[child].break_inside = raikiri_style::property::BreakInside::Auto;
    doc.nodes[child].layout.padding.top = 4.0;
    assert!(!with_resumed_session(&mut doc, |session| {
        can_balance_single_paragraph(session, child)
    }));
    doc.nodes[child].layout.padding.top = 0.0;
    doc.nodes[child].layout.border.bottom = 4.0;
    assert!(!with_resumed_session(&mut doc, |session| {
        can_balance_single_paragraph(session, child)
    }));
    doc.nodes[child].layout.border.bottom = 0.0;
    // The container's own padding, border and direction are no concern of
    // its paragraph.
    assert!(balances("padding-left:4px", ""));
    assert!(balances("padding-left:4px;border-top:1px solid", ""));
    assert!(balances("direction:rtl", ""));
}

#[test]
fn balanced_stack_height_ends_where_the_heights_have_no_float_between_them() {
    // A float 40px tall and a paragraph of 2001 lines 20px tall beside it:
    // around 20000px, adjacent `f32` values are farther apart than the
    // search tolerance, so the search ends on the precision of the heights.
    let lines: Vec<(f32, f32)> = (0..2001)
        .map(|line| (line as f32 * 20.0, line as f32 * 20.0 + 20.0))
        .collect();
    let total = 2001.0 * 20.0;
    let children = [
        StackedChild::atomic(0.0, 40.0),
        StackedChild {
            top: 0.0,
            bottom: total,
            lines,
            ..StackedChild::atomic(0.0, total)
        },
    ];
    let height = balanced_stack_height(&children, 2, total, (1, 1));
    assert_eq!(height, 20020.0);
}

#[test]
fn balanced_stack_height_ends_for_a_cut_box_far_taller_than_the_stack() {
    // A box cut at column ends, 10,000,000px tall, then a negative margin
    // that brings the stack back to 1px: the columns tried are far shorter
    // than the box, and past 2^23 adding one to an `f32` offset no longer
    // moves it, so the search has to stop at the last column.
    let children = [
        StackedChild::sliced(0.0, 10_000_000.0),
        StackedChild::atomic(1.0, 1.0),
    ];
    assert_eq!(
        fill_stacked_columns(&children, 2, 0.5, (1, 1)),
        (false, 0.5)
    );
    assert!(!fill_stacked_columns(&children, usize::MAX, 0.5, (1, 1)).0);
    let height = balanced_stack_height(&children, 2, 1.0, (1, 1));
    assert_eq!(height, 1.0);
}

#[test]
fn balanced_column_height_rejects_empty_unavailable_or_invalid_inputs() {
    let context = FragmentationContext {
        rtl: false,
        available_width: 200.0,
        available_height: None,
        column_fill: raikiri_style::property::ColumnFillValue::Balance,
        column_width: 100.0,
        column_count: 2,
        column_gap: 0.0,
        column_index: 0,
        origin_x: 0.0,
        origin_y: 0.0,
        orphans: 1,
        widows: 1,
    };

    assert_eq!(balanced_column_height(&[], context), None);
    assert_eq!(
        balanced_column_height(&[(0.0, 10.0)], context.in_column(2, 200.0, 0.0)),
        None
    );
    assert_eq!(balanced_column_height(&[(10.0, 0.0)], context), None);
}

#[test]
fn balanced_column_height_keeps_the_orphans_of_every_column_before_a_break() {
    let context = |column_count: usize, orphans: usize, widows: usize| FragmentationContext {
        rtl: false,
        available_width: 100.0 * column_count as f32,
        available_height: None,
        column_fill: raikiri_style::property::ColumnFillValue::Balance,
        column_width: 100.0,
        column_count,
        column_gap: 0.0,
        column_index: 0,
        origin_x: 0.0,
        origin_y: 0.0,
        orphans,
        widows,
    };
    let lines = |count: usize| {
        (0..count)
            .map(|index| (index as f32 * 10.0, index as f32 * 10.0 + 10.0))
            .collect::<Vec<_>>()
    };
    let height = |count: usize, columns: usize, orphans: usize, widows: usize| {
        balanced_column_height(&lines(count), context(columns, orphans, widows))
            .expect("the lines balance")
    };
    let assert_height = |got: f32, expected: f32| {
        assert!(
            (got - expected).abs() < 0.01,
            "balanced height {got}, expected {expected}"
        );
    };

    // Two lines split 1|1 only when `orphans` lets a column hold one.
    assert_height(height(2, 2, 1, 1), 10.0);
    assert_height(height(2, 2, 2, 2), 20.0);
    // The columns after the first give up lines to `widows`; a column before
    // a break keeps `orphans`.
    assert_height(height(3, 3, 2, 2), 20.0);
    assert_height(height(3, 2, 2, 2), 20.0);
    assert_height(height(4, 2, 3, 1), 30.0);
    assert_height(height(5, 3, 3, 1), 30.0);
    assert_height(height(4, 2, 1, 3), 30.0);
    // More `orphans` than lines leave one column, whatever the count.
    assert_height(height(2, 2, 3, 1), 20.0);
    // The last column may hold fewer lines than `widows` asks for.
    assert_height(height(5, 2, 3, 3), 30.0);

    // Lines of different heights take the least height whose columns keep the
    // `orphans`, even when a taller height gives the first column more lines
    // and leaves the second one too few.
    let uneven = [
        (0.0, 10.0),
        (10.0, 30.0),
        (30.0, 50.0),
        (50.0, 70.0),
        (70.0, 110.0),
    ];
    assert_height(
        balanced_column_height(&uneven, context(3, 2, 1)).expect("uneven lines"),
        40.0,
    );
    // The columns grow through several steps when each next height still
    // leaves a column too short (each case is measured in Chromium).
    let heights = |heights: &[f32]| {
        let mut top = 0.0;
        heights
            .iter()
            .map(|height| {
                let extent = (top, top + height);
                top += height;
                extent
            })
            .collect::<Vec<_>>()
    };
    for (line_heights, expected) in [
        ([10.0, 10.0, 20.0, 10.0, 10.0], 40.0),
        ([20.0, 20.0, 20.0, 30.0, 10.0], 60.0),
        ([30.0, 30.0, 10.0, 20.0, 30.0], 70.0),
    ] {
        assert_height(
            balanced_column_height(&heights(&line_heights), context(3, 3, 1)).expect("steps"),
            expected,
        );
    }
    // An `orphans` larger than the lines makes the columns tall enough for
    // all of them, without a step for each line.
    assert_height(height(2000, 2, 100_000, 1), 20_000.0);
    // The first `orphans` lines and the last `widows` lines set the least
    // height the columns start from; the widows give way to the orphans.
    assert_height(height(7, 3, 2, 4), 40.0);
    assert_height(height(5, 3, 2, 4), 30.0);
    assert_height(height(10, 3, 3, 5), 50.0);

    // A definite height caps the columns. When no height below the cap keeps
    // the `orphans`, the columns take the cap, and the lines that do not fit
    // continue in overflow columns.
    let capped = |count: usize, cap: f32, orphans: usize| {
        let context = FragmentationContext {
            available_height: Some(cap),
            ..context(2, orphans, 1)
        };
        balanced_column_height(&lines(count), context)
    };
    assert_height(capped(4, 25.0, 3).expect("capped"), 25.0);
    assert_height(capped(4, 25.0, 2).expect("capped"), 20.0);
    // Lines that need more columns than the cap leaves have nothing to balance.
    assert_eq!(capped(8, 25.0, 2), None);
}

#[test]
fn line_ranges_in_columns_preserves_offsets_and_satisfies_widows() {
    let context = FragmentationContext {
        rtl: false,
        available_width: 300.0,
        available_height: Some(100.0),
        column_fill: raikiri_style::property::ColumnFillValue::Balance,
        column_width: 100.0,
        column_count: 3,
        column_gap: 0.0,
        column_index: 1,
        origin_x: 0.0,
        origin_y: 0.0,
        orphans: 1,
        widows: 2,
    };
    let extents = [
        (0.0, 10.0),
        (20.0, 30.0),
        (40.0, 50.0),
        (60.0, 70.0),
        (100.0, 110.0),
    ];

    assert_eq!(
        line_ranges_in_columns(&extents, context, true),
        vec![(0, 3, 1), (3, 5, 2)],
    );
}

#[test]
fn line_ranges_in_columns_balances_when_height_is_indefinite_and_handles_empty_columns() {
    let context = FragmentationContext {
        rtl: false,
        available_width: 300.0,
        available_height: None,
        column_fill: raikiri_style::property::ColumnFillValue::Balance,
        column_width: 100.0,
        column_count: 3,
        column_gap: 0.0,
        column_index: 0,
        origin_x: 0.0,
        origin_y: 0.0,
        orphans: 1,
        widows: 1,
    };
    let extents = [
        (0.0, 10.0),
        (20.0, 30.0),
        (40.0, 50.0),
        (60.0, 70.0),
        (80.0, 90.0),
    ];

    assert_eq!(
        line_ranges_in_columns(&extents, context, false),
        vec![(0, 2, 0), (2, 4, 1), (4, 5, 2)],
    );
    assert!(line_ranges_in_columns(&[], context, false).is_empty());
    assert!(line_ranges_in_columns(&extents, context.in_column(3, 300.0, 0.0), false).is_empty());
    assert!(line_ranges_in_columns(&extents, context.in_column(3, 300.0, 0.0), true).is_empty());
    // Past the last column of a definite-height container, the lines continue
    // through as many overflow columns as they need.
    let definite = FragmentationContext {
        available_height: Some(30.0),
        ..context
    };
    assert_eq!(
        line_ranges_in_columns(&extents, definite.in_column(3, 300.0, 0.0), false),
        vec![(0, 2, 3), (2, 4, 4), (4, 5, 5)],
    );
    // Lines that start in the declared columns continue past them too.
    let short = FragmentationContext {
        available_height: Some(20.0),
        ..context
    };
    assert_eq!(
        line_ranges_in_columns(&extents, short, false),
        vec![(0, 1, 0), (1, 2, 1), (2, 3, 2), (3, 4, 3), (4, 5, 4)],
    );
}

#[test]
fn multicol_subtree_has_float_skips_hidden_descendants() {
    let mut doc = Document::new();
    let root = doc.append_element(Some(0), "div", None::<&str>);
    let hidden = doc.append_element(Some(root), "div", None::<&str>);
    doc.append_element(Some(hidden), "div", Some("float:left"));
    bridged(&mut doc);
    doc.set_display(hidden, raikiri_style::property::DisplayValue::None);
    doc.nodes[hidden].formatting_context = FormattingContext::None;

    assert!(!with_resumed_session(&mut doc, |session| {
        multicol_subtree_has_float(session, root)
    }));

    doc.set_display(hidden, raikiri_style::property::DisplayValue::Block);
    doc.nodes[hidden].formatting_context = FormattingContext::Block;
    assert!(with_resumed_session(&mut doc, |session| {
        multicol_subtree_has_float(session, root)
    }));
}

#[test]
fn only_a_float_child_the_columns_can_place_counts_as_a_direct_float() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let block = "display:block;height:20px";
    let float = "display:block;float:right;width:20px;height:20px";
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let mut container = |children: &[&str]| {
        let container = doc.append_element(
            Some(body),
            "div",
            Some("display:block;column-count:2;width:100px;height:40px;font:20px/20px Ahem"),
        );
        for css in children {
            doc.append_element(Some(container), "div", Some(*css));
        }
        container
    };
    let empty = container(&[]);
    let blocks = container(&[block, block]);
    let leading = container(&[float, block]);
    let trailing = container(&[block, float]);
    let nested = container(&[block]);
    let hidden = container(&[block, "display:none;float:left"]);
    let margin = container(&["display:block;height:20px;margin-bottom:20px", float]);
    let hidden_margin = container(&[block, float]);
    let inline = container(&[float]);
    let wrapper = doc.nodes[nested].children[0];
    doc.append_element(Some(wrapper), "div", Some(float));
    let wrapper = doc.nodes[hidden_margin].children[0];
    doc.append_element(Some(wrapper), "div", Some("display:none;margin-top:20px"));
    doc.append_text(inline, "A B");
    doc.set_font_collection(crate::layout::test_support::ifc_ahem_fonts());

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 300.0;
    page.height = 400.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");
    assert!(doc.nodes[inline].ifc.is_some());

    for (container, expected) in [
        (empty, false),
        (blocks, false),
        (leading, true),
        (trailing, true),
        // A float inside a child is not one of the container's own.
        (nested, false),
        // A float that is not rendered is none.
        (hidden, false),
        // Adjoining margins collapse on the block layout, and lines of the
        // container's own are laid out beside the float there.
        (margin, false),
        (inline, false),
        // A margin that is not rendered collapses with nothing.
        (hidden_margin, true),
    ] {
        assert_eq!(
            with_bridged_session(&mut doc, |session| {
                multicol_has_direct_float(session, container)
            }),
            expected
        );
    }
}

#[test]
fn flex_float_chain_is_not_a_scope_without_a_multicol_ancestor() {
    let mut doc = Document::new();
    let node = doc.append_element(Some(0), "div", None::<&str>);

    assert!(
        !with_bridged_session(&mut doc, |session| FlexFloatChain::of_ancestors(
            session, node
        ))
        .is_scope()
    );
}

// The chain carried down a traversal must agree with walking every node's
// ancestors, for every arrangement of the boxes that end or extend a chain.
#[test]
fn flex_float_chain_matches_an_ancestor_walk() {
    /// What a box of the chain is: plain, a row or column flex container, a
    /// float, a vertical writing mode, or a horizontal or vertical multicol
    /// container.
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Plain,
        RowFlex,
        ColumnFlex,
        Float,
        Vertical,
        HorizontalMulticol,
        VerticalMulticol,
    }
    const KINDS: [Kind; 7] = [
        Kind::Plain,
        Kind::RowFlex,
        Kind::ColumnFlex,
        Kind::Float,
        Kind::Vertical,
        Kind::HorizontalMulticol,
        Kind::VerticalMulticol,
    ];
    // Walk the ancestors of the box at `depth` from the box itself up.
    fn walk(kinds: &[Kind], depth: usize) -> bool {
        let mut has_row_flex = false;
        let mut has_float = false;
        for kind in kinds[..=depth].iter().rev() {
            has_float |= *kind == Kind::Float;
            match kind {
                Kind::Vertical => return false,
                Kind::HorizontalMulticol | Kind::VerticalMulticol => {
                    return has_row_flex && has_float && *kind == Kind::HorizontalMulticol;
                }
                _ => {}
            }
            has_row_flex |= *kind == Kind::RowFlex;
        }
        false
    }
    for mut arrangement in 0..KINDS.len().pow(4) {
        let mut kinds = Vec::new();
        for _ in 0..4 {
            kinds.push(KINDS[arrangement % KINDS.len()]);
            arrangement /= KINDS.len();
        }
        let mut doc = Document::new();
        let mut parent = 0;
        let mut nodes = Vec::new();
        for kind in &kinds {
            let css = match kind {
                Kind::RowFlex => "display:flex",
                Kind::ColumnFlex => "display:flex;flex-direction:column",
                Kind::Float => "float:left",
                Kind::Vertical => "display:block;writing-mode:vertical-rl",
                Kind::HorizontalMulticol => "display:block;column-count:2",
                Kind::VerticalMulticol => "display:block;writing-mode:vertical-rl;column-count:2",
                Kind::Plain => "display:block",
            };
            let node = doc.append_element(Some(parent), "div", Some(css));
            nodes.push(node);
            parent = node;
        }
        let cascade = cascaded(&doc);
        let tree = LayoutSession::bridged(&mut doc, &cascade);
        let mut carried = FlexFloatChain::of_ancestors(&tree, 0);
        for (depth, &node) in nodes.iter().enumerate() {
            carried = carried.below(&tree, node);
            assert_eq!(carried.is_scope(), walk(&kinds, depth));
            assert_eq!(
                FlexFloatChain::of_ancestors(&tree, node).is_scope(),
                walk(&kinds, depth)
            );
        }
    }
}

#[test]
fn ancestor_facts_resolve_each_chain_once_from_the_top() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    crate::layout::test_support::with_ahem(&mut doc);
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let sized = doc.append_element(Some(body), "div", Some("display:block;width:400px"));
    let half = doc.append_element(Some(sized), "div", Some("display:block;width:50%"));
    let auto = doc.append_element(Some(half), "div", Some("display:block"));
    let intrinsic = doc.append_element(
        Some(auto),
        "div",
        Some("width:min-content;position:absolute"),
    );
    let flex = doc.append_element(Some(intrinsic), "div", Some("display:flex"));
    let vertical = doc.append_element(
        Some(flex),
        "div",
        Some("display:block;writing-mode:vertical-rl"),
    );
    let leaf = doc.append_element(Some(vertical), "div", Some("display:block"));
    let late_parent = doc.append_element(Some(body), "div", Some("display:block;width:30px"));
    // Reparent under a later arena index and keep both DOM edge representations consistent.
    doc.detach_from_parent(half);
    doc.attach_child(late_parent, half);
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    crate::layout::bridge::apply_computed_to_style(&mut doc, &cascade).expect("bridge");
    let facts = AncestorFacts::new(&doc, &cascade, 800.0);

    assert_eq!(facts.content_width[sized], 400.0);
    assert_eq!(facts.content_width[half], 15.0);
    assert_eq!(facts.content_width[leaf], 15.0);
    assert_eq!(facts.authored_containing_width(half), Some(30.0));
    assert_eq!(facts.authored_containing_width(auto), Some(15.0));
    // `min-content` is intrinsic, so the search continues past it.
    assert_eq!(facts.authored_containing_width(flex), Some(15.0));
    assert!(!facts.out_of_flow_ancestor[intrinsic]);
    assert!(facts.out_of_flow_ancestor[flex]);
    assert!(!facts.non_block_flow_ancestor[flex]);
    assert!(facts.non_block_flow_ancestor[vertical]);
    assert!(!facts.vertical[flex]);
    assert!(facts.vertical[vertical] && facts.vertical[leaf]);
    assert!(!facts.multicol_ancestor[leaf]);
    assert_eq!(facts.authored_containing_width(html), None);
}

#[test]
fn avoid_page_min_block_child_can_continue_across_columns() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let multicol = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:40px;column-count:2;column-gap:0"),
    );
    let child = doc.append_element(
        Some(multicol),
        "div",
        Some("display:block;min-block-size:20px;break-inside:avoid-page"),
    );
    for _ in 0..8 {
        doc.append_text(child, "line");
        doc.append_element(Some(child), "br", None::<&str>);
    }

    layout_nested_flex_float_fixture(&mut doc);
    assert!(!doc.nodes[child].has_logical_min_block_size);
    assert!(doc.nodes[child].is_ifc_root());
    let ranges = doc.nodes[child]
        .ifc_multicol_fragments()
        .expect("column line ranges");
    assert!(
        ranges.iter().any(|range| range.fragmentainer > 0),
        "avoid-page must allow the text to reach another column"
    );
}

#[test]
fn multicol_max_fragmentainer_height_applies_border_box_max_height() {
    let mut doc = Document::new();
    let node = doc.append_element(
        Some(0),
        "div",
        Some("box-sizing:border-box;max-height:100px"),
    );
    bridged(&mut doc);

    assert_eq!(
        with_bridged_session(&mut doc, |session| multicol_max_fragmentainer_height(
            session, node, 120.0, true, None, None
        )),
        Some(100.0),
    );
}

#[test]
fn multicol_min_constrained_child_requires_all_constraints() {
    let constrained = |child_css: &str| {
        let mut doc = Document::new();
        let parent = doc.append_element(Some(0), "div", Some("display:block"));
        doc.append_element(
            Some(parent),
            "div",
            Some(format!("display:block;{child_css}")),
        );
        with_bridged_session(&mut doc, |session| {
            multicol_has_min_constrained_child(session, parent)
        })
    };

    // The logical minimum counts once it wins over the physical one and the
    // box avoids breaks inside it.
    assert!(constrained("min-block-size:40px;break-inside:avoid"));
    assert!(!constrained("min-block-size:auto;break-inside:avoid"));
    assert!(!constrained("min-block-size:40px"));
    assert!(!constrained("min-height:40px;break-inside:avoid"));
}

#[test]
fn authored_containing_width_uses_the_cascade_resolved_ch_width() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:4ch;font-size:25px;font-family:monospace"),
    );
    let text = doc.append_text(container, "test");
    doc.set_font_collection(crate::fonts::system_font_collection());
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    apply_computed_to_style(&mut doc, &cascade).expect("styles");

    let taffy_width = with_bridged_session(&mut doc, |session| {
        style_dimension_length(style_of(session, container).size().width)
    })
    .expect("cascade-resolved ch width should be a finite length");
    assert_eq!(
        AncestorFacts::new(&doc, &cascade, 800.0).authored_containing_width(text),
        Some(taffy_width),
    );
}

#[test]
fn authored_containing_width_uses_content_box_for_border_box_ancestor() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:250px;box-sizing:border-box;border:3px solid"),
    );
    let text = doc.append_text(container, "generated text");
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    apply_computed_to_style(&mut doc, &cascade).expect("styles");

    assert_eq!(
        AncestorFacts::new(&doc, &cascade, 800.0).authored_containing_width(text),
        Some(244.0),
    );
}

#[test]
fn content_widths_resolve_a_cascade_ch_calc_with_a_percentage() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(Some(body), "div", Some("display:block;width:200px"));
    let sized = doc.append_element(
        Some(container),
        "div",
        Some("display:block;width:calc(50% + 2ch);font-family:Ahem;font-size:10px"),
    );
    let text = doc.append_text(sized, "x");
    doc.set_font_collection(crate::layout::ifc::test_support::ahem_fonts());
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    apply_computed_to_style(&mut doc, &cascade).expect("styles");

    // Half of the 200px container plus two 10px Ahem "0" advances.
    assert_eq!(
        AncestorFacts::new(&doc, &cascade, 800.0).authored_containing_width(text),
        Some(120.0),
    );
    let facts = AncestorFacts::new(&doc, &cascade, 800.0);
    assert_eq!(facts.content_width[sized], 120.0);
}

#[test]
fn content_widths_skip_a_cascade_ch_width_on_display_contents() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(Some(body), "div", Some("display:block;width:800px"));
    let contents = doc.append_element(
        Some(container),
        "div",
        Some("display:contents;width:calc(50% + 2ch);font-family:Ahem;font-size:10px"),
    );
    let half = doc.append_element(Some(contents), "div", Some("display:block;width:50%"));
    let text = doc.append_text(half, "x");
    doc.set_font_collection(crate::layout::ifc::test_support::ahem_fonts());
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    apply_computed_to_style(&mut doc, &cascade).expect("styles");

    // The contents element has no box, so the child halves the 800px container.
    assert_eq!(
        AncestorFacts::new(&doc, &cascade, 1000.0).authored_containing_width(text),
        Some(400.0),
    );
    let facts = AncestorFacts::new(&doc, &cascade, 1000.0);
    assert_eq!(facts.content_width[half], 400.0);
}

#[test]
fn authored_containing_width_preserves_percentage_fallback_behavior() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(Some(body), "div", Some("display:block;width:200px"));
    let percentage = doc.append_element(Some(container), "div", Some("display:block;width:50%"));
    let text = doc.append_text(percentage, "percentage");
    let auto_text = doc.append_text(body, "auto");
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");

    assert_eq!(
        AncestorFacts::new(&doc, &cascade, 800.0).authored_containing_width(text),
        Some(100.0),
    );
    assert_eq!(
        AncestorFacts::new(&doc, &cascade, 800.0).authored_containing_width(auto_text),
        None,
    );
}

#[test]
fn compute_multicol_layout_moves_break_avoid_min_height_children_to_the_next_column() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;column-gap:20px;width:200px;height:60px"),
    );
    // Children that hold no lines are cut at the column edges, minimum
    // block size and all.
    let a = doc.append_element(
        Some(container),
        "div",
        Some("display:block;min-block-size:40px;break-inside:avoid"),
    );
    let b = doc.append_element(
        Some(container),
        "div",
        Some("display:block;min-block-size:40px;break-inside:avoid"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 300.0;
    page.height = 200.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    // The second box does not fit below the first, and avoids a break
    // inside, so it starts the second column.
    let location = |id: usize| {
        let layout = doc.nodes[id].layout;
        (layout.location.x, layout.location.y, layout.size.height)
    };
    assert_eq!(location(a), (0.0, 0.0, 40.0));
    assert_eq!(location(b), (110.0, 0.0, 40.0));
    assert!(!doc.nodes[b].needs_relative_block_paint_offset);
}

#[test]
fn compute_multicol_layout_spaces_min_height_children_when_slicing_fails() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;column-gap:20px;width:200px;height:60px"),
    );
    let a = doc.append_element(
        Some(container),
        "div",
        Some("display:block;min-block-size:40px;break-inside:avoid"),
    );
    let b = doc.append_element(
        Some(container),
        "div",
        Some("display:block;min-block-size:40px;break-inside:avoid"),
    );
    // A rounded box taller than a column would be cut, and painting cannot
    // slice its corners, so the children are not sliced at all.
    doc.append_element(
        Some(container),
        "div",
        Some("display:block;height:70px;border:2px solid;border-radius:2px"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 300.0;
    page.height = 200.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    // The children keep the stacked approximation: `child_height + 2 *
    // |fragmentainer_height - child_height|` apart.
    let child_height = doc.nodes[a].layout.size.height;
    let step = child_height + 2.0 * (60.0_f32 - child_height).abs();
    assert_eq!(child_height, 40.0);
    assert_eq!(doc.nodes[a].layout.location.y, 0.0);
    assert_eq!(doc.nodes[b].layout.location.y, step);
    assert!(doc.nodes[b].needs_relative_block_paint_offset);
}

#[test]
fn manual_column_block_position_provenance_resets_on_relayout() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;width:200px;height:60px"),
    );
    let child = doc.append_element(
        Some(container),
        "div",
        Some("display:block;min-block-size:40px;break-inside:avoid;position:relative;top:12px"),
    );
    let rules = build_rule_tree(&doc);
    let mut cascade = cascade(&doc, &rules).expect("cascade");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("column layout");
    assert!(doc.nodes[child].needs_relative_block_paint_offset());

    cascade.computed[container].column_count = ColumnCountValue::Auto;
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("ordinary block layout");
    assert!(!doc.nodes[child].needs_relative_block_paint_offset());
    assert_eq!(doc.nodes[child].layout.location.y, 12.0);
}

#[test]
fn balanced_auto_multicol_updates_its_container_fragment_height() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;column-count:2;column-gap:0;background:green"),
    );
    for (height, extra) in [(25, ""), (50, ""), (25, ";break-before:avoid"), (50, "")] {
        doc.append_element(
            Some(container),
            "div",
            Some(&format!("display:block;height:{height}px{extra}")),
        );
    }

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    assert_eq!(doc.nodes[container].layout.size.height, 100.0);
    let fragment = doc
        .fragment_tree
        .fragments
        .iter()
        .find(|fragment| fragment.node_id == container)
        .expect("multicol container fragment");
    assert_eq!(fragment.rect.height, 100.0);
}

#[test]
fn compute_multicol_layout_clamps_auto_height_to_the_largest_min_constrained_child() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;column-gap:20px;width:200px"),
    );
    let a = doc.append_element(
        Some(container),
        "div",
        Some("display:block;min-block-size:40px;break-inside:avoid"),
    );
    let _b = doc.append_element(
        Some(container),
        "div",
        Some("display:block;min-block-size:40px;break-inside:avoid"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 300.0;
    page.height = 400.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    // An ordinary auto-height block container would size to the *sum*
    // of its two 40px min-height children (80px). A multicol container
    // with min-constrained children instead clamps its own auto used
    // height to the largest child's used height: the children overflow
    // the box rather than growing it (see the comment above this
    // clamp in `compute_multicol_layout`).
    let child_height = doc.nodes[a].layout.size.height;
    assert!(child_height > 0.0, "child_height={child_height}");
    assert!(
        (doc.nodes[container].layout.size.height - child_height).abs() < 0.01,
        "container height={}, expected clamp to child height={child_height}",
        doc.nodes[container].layout.size.height,
    );
}

#[test]
fn multicol_definite_dimension_resolves_absolute_length_regardless_of_basis() {
    let doc = Document::new();
    assert_eq!(
        multicol_definite_dimension(&doc, Dimension::length(120.5), None),
        Some(120.5)
    );
    assert_eq!(
        multicol_definite_dimension(&doc, Dimension::length(120.5), Some(9999.0)),
        Some(120.5)
    );
}

#[test]
fn multicol_definite_dimension_resolves_percent_against_the_given_basis() {
    let doc = Document::new();
    assert_eq!(
        multicol_definite_dimension(&doc, Dimension::percent(0.25), Some(200.0)),
        Some(50.0)
    );
}

#[test]
fn multicol_definite_dimension_resolves_percent_against_a_zero_default_basis() {
    // `basis` defaults to 0.0 when the caller has no known containing
    // block size yet, so a percentage resolves to zero rather than
    // `None`.
    let doc = Document::new();
    assert_eq!(
        multicol_definite_dimension(&doc, Dimension::percent(0.5), None),
        Some(0.0)
    );
}

#[test]
fn multicol_definite_dimension_returns_none_for_intrinsic_sizing_keywords() {
    // Every non-definite keyword collapses to `None`: the caller falls
    // back to Taffy's ordinary intrinsic-sizing pass instead of a used
    // length.
    let doc = Document::new();
    for dimension in [
        Dimension::auto(),
        Dimension::min_content(),
        Dimension::max_content(),
        Dimension::fit_content(),
        Dimension::fit_content_px(40.0),
        Dimension::fit_content_percent(0.5),
        Dimension::stretch(),
        Dimension::content(),
    ] {
        assert_eq!(
            multicol_definite_dimension(&doc, dimension, Some(200.0)),
            None
        );
    }
}

#[test]
fn multicol_definite_dimension_clamps_a_negative_length_to_zero() {
    let doc = Document::new();
    assert_eq!(
        multicol_definite_dimension(&doc, Dimension::length(-25.0), None),
        Some(0.0)
    );
}

#[test]
fn multicol_definite_dimension_returns_none_for_a_non_finite_result() {
    // An infinite basis makes the resolved percentage non-finite; the
    // `is_finite()` guard turns that into `None` rather than an
    // infinite used size.
    let doc = Document::new();
    assert_eq!(
        multicol_definite_dimension(&doc, Dimension::percent(0.5), Some(f32::INFINITY)),
        None
    );
}

#[test]
fn relayout_nested_multicol_children_column_places_a_block_sibling_of_an_empty_direct_text_child() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    // An *auto*-height multicol container (unlike the definite-height
    // test above) routes every child through the auto-measurement pass
    // first (`auto_measurements` is `Some` here), which has its own
    // copy of the "reset a direct text child's style before measuring"
    // branch. An empty text node never gets a shaped layout, so it leaves
    // the container's auto height alone while the node still participates
    // in `relayout_nested_multicol_children`'s child list.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;column-gap:20px;width:200px"),
    );
    let a = doc.append_element(
        Some(container),
        "div",
        // A scroll container is monolithic in columns on screen, so it is
        // not sliced into them and keeps the strategy this test covers.
        Some("display:block;height:30px;overflow:hidden"),
    );
    let _text = doc.append_text(container, "");
    doc.set_fragmentation_media(raikiri_style::MediaType::Screen);

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 300.0;
    page.height = 200.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    // `a`'s width narrowing from the container's full 200px to one
    // 90px column ((200 - 20) / 2) is only possible through the custom
    // nested-fragmentation path -- the ordinary Taffy block algorithm
    // would stretch it to the full content width instead. That path
    // only runs by measuring every child in `children`, the empty
    // text node included, so this indirectly exercises its branch.
    assert!((doc.nodes[a].layout.size.width - 90.0).abs() < 0.01);
    assert!((doc.nodes[container].layout.size.height - 30.0).abs() < 0.01);
}

#[test]
fn vertical_multicol_children_take_their_logical_minimum_along_the_block_axis() {
    use raikiri_style::{build_rule_tree, cascade};

    // Chromium: the columns are 156px long down the page, 16px apart, and a
    // box that avoids a break starts the next column when the one it would
    // start in cannot hold it.
    for writing_mode in ["vertical-rl", "vertical-lr"] {
        for (container_size, block_size, second_y) in [
            ("", 40.0, 172.0),
            ("block-size:30px", 30.0, 344.0),
            ("block-size:60px", 60.0, 172.0),
        ] {
            let mut doc = Document::new();
            let html = doc.append_element(
                Some(0),
                "html",
                Some(format!("writing-mode:{writing_mode}")),
            );
            let body = doc.append_element(Some(html), "body", None::<&str>);
            let container = doc.append_element(
                Some(body),
                "div",
                Some(format!(
                    "display:block;column-count:3;inline-size:500px;{container_size}"
                )),
            );
            let children: Vec<_> = (0..2)
                .map(|_| {
                    doc.append_element(
                        Some(container),
                        "div",
                        Some("display:block;min-block-size:40px;break-inside:avoid"),
                    )
                })
                .collect();
            let rules = build_rule_tree(&doc);
            let cascade = cascade(&doc, &rules).expect("cascade Ok");
            let mut page = raikiri_traits::PageBox::new();
            page.width = 800.0;
            page.height = 600.0;
            layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

            let size = doc.nodes[container].layout.size;
            assert_eq!((size.width, size.height), (block_size, 500.0));
            for &child in &children {
                let size = doc.nodes[child].layout.size;
                assert_eq!((size.width, size.height), (40.0, 156.0));
            }
            assert_eq!(doc.nodes[children[0]].layout.location.y, 0.0);
            assert_eq!(doc.nodes[children[1]].layout.location.y, second_y);
        }
    }
}

#[test]
fn vertical_multicol_child_spans_its_column_past_a_physical_min_height() {
    use raikiri_style::{build_rule_tree, cascade};

    // Chromium: `min-height` is the minimum inline size of a vertical box,
    // which the column already gives it, and `min-block-size` its width.
    for (minimum, width) in [
        ("min-block-size:40px;min-height:80px", 40.0),
        (
            "min-block-size:calc(20px + 20px);min-height:calc(60px + 20px)",
            40.0,
        ),
        ("min-block-size:40px;min-height:50%", 40.0),
        ("min-height:80px", 0.0),
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("writing-mode:vertical-rl"));
        let body = doc.append_element(Some(html), "body", None::<&str>);
        let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:200px;height:160px;column-count:1"),
        );
        let child = doc.append_element(
            Some(parent),
            "div",
            Some(format!("display:block;{minimum}")),
        );
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        let mut page = raikiri_traits::PageBox::new();
        page.width = 800.0;
        page.height = 600.0;
        layout_single_page(&mut doc, &cascade, page).expect("layout Ok");
        let size = doc.nodes[child].layout.size;
        assert_eq!((size.width, size.height), (width, 160.0), "{minimum}");
    }
}

#[test]
fn relayout_nested_flex_float_records_column_local_geometry() {
    let (mut doc, multicol, second_float) = nested_flex_float_fixture("row", "horizontal-tb", 160);
    layout_nested_flex_float_fixture(&mut doc);

    let style = doc.nodes.multicol_style(multicol).expect("multicol style");
    let context = FragmentationContext::resolve(300.0, None, style).expect("fragment context");
    assert_eq!(context.column_count, 2);
    assert!((context.column_width - 142.0).abs() < 0.01);
    assert!((context.column_gap - 16.0).abs() < 0.01);

    let float_fragments: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == second_float)
        .collect();
    assert!(
        !float_fragments.is_empty(),
        "the nested float needs a final fragment placement"
    );
    assert_eq!(float_fragments.len(), 1);
    assert_eq!(float_fragments[0].fragmentainer, 3);
    assert!((float_fragments[0].rect.y - 30.0).abs() < 0.01);
    let flex_item = doc.parent_of(second_float).expect("flex item parent");
    let tall_float = *doc.nodes[flex_item]
        .children
        .first()
        .expect("first float child");
    let flex_item_fragments: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .enumerate()
        .filter(|(_, fragment)| fragment.node_id == flex_item)
        .collect();
    assert_eq!(flex_item_fragments.len(), 4);
    assert!(
        flex_item_fragments
            .iter()
            .enumerate()
            .all(|(index, (_, fragment))| {
                fragment.fragmentainer == index
                    && fragment.fragment_index == index
                    && fragment.fragment_count == 4
            })
    );
    let (last_column_item, item_fragment) = flex_item_fragments[3];
    assert_eq!(float_fragments[0].parent, Some(last_column_item));
    let item_clip = item_fragment
        .fragmentainer_clip
        .expect("flex item fragment clip");
    assert!((item_clip.rect.x - context.column_offset_x(3)).abs() < 0.01);
    assert!((item_clip.rect.width - context.column_width).abs() < 0.01);
    assert!((item_clip.rect.height - 160.0).abs() < 0.01);
    let tall_fragment = doc
        .fragment_tree
        .fragments
        .iter()
        .find(|fragment| fragment.node_id == tall_float)
        .expect("first float fragment");
    assert_eq!(tall_fragment.fragmentainer, 0);
    assert_eq!(tall_fragment.parent, Some(flex_item_fragments[0].0));
    assert!(
        float_fragments
            .iter()
            .all(|fragment| (fragment.rect.y - 510.0).abs() > 0.01)
    );
    assert!(
        float_fragments
            .iter()
            .all(|fragment| fragment.fragmentainer_clip.is_some())
    );
    let clip = float_fragments[0]
        .fragmentainer_clip
        .expect("float fragment clip");
    assert!(clip.rect.x.abs() < 0.01);
    assert!((clip.rect.width - context.column_width).abs() < 0.01);
    assert!((clip.rect.height - 160.0).abs() < 0.01);
    assert!(float_fragments.iter().enumerate().all(|(index, fragment)| {
        fragment.fragment_index == index && fragment.fragment_count == float_fragments.len()
    }));
}

#[test]
fn nested_flex_float_continues_text_past_declared_columns() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let multicol = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:40px;column-count:2;column-gap:0"),
    );
    let flex = doc.append_element(
        Some(multicol),
        "div",
        Some("display:flex;flex-direction:row"),
    );
    let item = doc.append_element(Some(flex), "div", None::<&str>);
    doc.append_element(Some(item), "div", Some("float:left;width:1px;height:1px"));
    for _ in 0..12 {
        doc.append_text(item, "line");
        doc.append_element(Some(item), "br", None::<&str>);
    }

    layout_nested_flex_float_fixture(&mut doc);
    let lines = doc.nodes[item].ifc_lines().expect("item lines");
    assert!(
        lines.len() >= 12,
        "all source lines must survive fragmentation"
    );
    let ranges = doc.nodes[item]
        .ifc_multicol_fragments()
        .expect("fragmentainer ranges");
    assert!(
        ranges.iter().any(|range| range.fragmentainer >= 2),
        "text must continue beyond the two declared columns"
    );
}

#[test]
fn tiny_fragmentainers_bound_nested_float_fragments() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let multicol = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;columns:2;max-height:0.001px"),
    );
    let flex = doc.append_element(
        Some(multicol),
        "div",
        Some("display:flex;flex-direction:row"),
    );
    let item = doc.append_element(
        Some(flex),
        "div",
        Some("font-size:0;line-height:0;margin-top:30px"),
    );
    let float = doc.append_element(Some(item), "div", Some("float:left;width:1px;height:2px"));
    doc.append_element(Some(item), "br", None::<&str>);

    layout_nested_flex_float_fixture(&mut doc);
    let count = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == float)
        .count();
    assert!(count > 1, "float must cross more than one column");
    assert!(count <= 1_024, "float expansion must remain bounded");
    let last_float = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == float)
        .max_by_key(|fragment| fragment.fragmentainer)
        .expect("last float fragment");
    let last_clip = last_float.fragmentainer_clip.expect("last float clip");
    assert!(
        last_float.fragmentainer as f32 * 0.001 + last_clip.rect.height >= 32.0,
        "the final float fragment must paint the remaining height"
    );
    let mut parent = last_float.parent;
    while let Some(parent_id) = parent {
        let ancestor = &doc.fragment_tree.fragments[parent_id];
        if let Some(clip) = ancestor.fragmentainer_clip {
            assert!(
                clip.rect.height >= last_clip.rect.height,
                "ancestor clips must include the float overflow"
            );
        }
        parent = ancestor.parent;
    }
}

#[test]
fn tiny_fragmentainers_keep_every_line_in_a_fragment() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let multicol = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;columns:2;max-height:0.001px"),
    );
    let flex = doc.append_element(
        Some(multicol),
        "div",
        Some("display:flex;flex-direction:row"),
    );
    let item = doc.append_element(Some(flex), "div", None::<&str>);
    doc.append_element(Some(item), "div", Some("float:left;width:1px;height:2px"));
    for _ in 0..12 {
        doc.append_text(item, "line");
        doc.append_element(Some(item), "br", None::<&str>);
    }

    layout_nested_flex_float_fixture(&mut doc);
    let lines = doc.nodes[item].ifc_lines().expect("item lines");
    // One line per source line: the trailing `<br>` ends the paragraph
    // without an empty line after it.
    assert_eq!(lines.len(), 12, "all source lines must survive");
    let ranges = doc.nodes[item]
        .ifc_multicol_fragments()
        .expect("fragmentainer ranges");
    let last_range = ranges.last().expect("last line range");
    assert_eq!(last_range.line_end, lines.len());
    // Every fragmentainer that holds a line has a fragment of the item.
    for range in ranges {
        assert!(
            doc.fragment_tree.fragments.iter().any(|fragment| {
                fragment.node_id == item && fragment.fragmentainer == range.fragmentainer
            }),
            "fragmentainer {} has no fragment",
            range.fragmentainer
        );
    }
}

#[test]
fn direct_nested_text_root_records_each_column_range() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let multicol = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;columns:2;column-gap:0;max-height:40px"),
    );
    let paragraph = doc.append_element(
        Some(multicol),
        "p",
        Some("display:block;margin:0;font-size:10px;line-height:10px"),
    );
    for _ in 0..8 {
        doc.append_text(paragraph, "line");
        doc.append_element(Some(paragraph), "br", None::<&str>);
    }

    layout_nested_flex_float_fixture(&mut doc);
    let lines = doc.nodes[paragraph].ifc_lines().expect("paragraph lines");
    let fragments: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == paragraph && fragment.line_start.is_some())
        .collect();
    assert!(fragments.len() >= 2, "text must span columns");
    assert_eq!(
        fragments.last().expect("last fragment").line_end,
        Some(lines.len())
    );
}

#[test]
fn multicol_block_children_with_lines_get_text_ranges() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let multicol = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;columns:2;column-gap:0;height:20px"),
    );
    let first = doc.append_element(
        Some(multicol),
        "div",
        Some("display:block;height:30px;font-size:10px;line-height:10px"),
    );
    doc.append_text(first, "one");
    doc.append_element(Some(first), "br", None::<&str>);
    let second = doc.append_element(
        Some(multicol),
        "div",
        Some("display:block;font-size:10px;line-height:10px"),
    );
    doc.append_text(second, "two");
    doc.append_element(Some(second), "br", None::<&str>);

    layout_nested_flex_float_fixture(&mut doc);
    assert_ne!(doc.nodes[multicol].layout_display(), Display::Flex);
    assert!(doc.nodes[first].is_ifc_root(), "first child must own lines");
    assert!(
        doc.nodes[first].ifc_multicol_fragments().is_some(),
        "column text ranges must be assigned"
    );
}

#[test]
fn reused_fragment_clip_expands_to_later_child_overflow() {
    let mut fragment = crate::fragment::LayoutFragment {
        node_id: 0,
        parent: None,
        fragmentainer: 0,
        rect: crate::fragment::FragmentRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 1.0,
        },
        fragmentainer_clip: Some(
            crate::fragment::FragmentRect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 1.0,
            }
            .into(),
        ),
        fragment_index: 0,
        fragment_count: 1,
        line_start: None,
        line_end: None,
    };
    extend_fragment_clip(&mut fragment, 2.0);
    assert_eq!(fragment.fragmentainer_clip.expect("clip").rect.height, 2.0);
    extend_fragment_clip(&mut fragment, 0.5);
    assert_eq!(fragment.fragmentainer_clip.expect("clip").rect.height, 2.0);
}

#[test]
fn relayout_nested_flex_float_records_only_committed_positions() {
    let (mut doc, _, second_float) = nested_flex_float_fixture("row", "horizontal-tb", 160);
    layout_nested_flex_float_fixture(&mut doc);

    let float_fragments: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == second_float)
        .collect();
    assert_eq!(
        float_fragments.len(),
        1,
        "the second float is committed once"
    );
    assert!(
        (float_fragments[0].rect.y - 510.0).abs() > 0.01,
        "the rejected intermediate float position must not be retained"
    );
    assert_eq!(float_fragments[0].fragment_index, 0);
    assert_eq!(float_fragments[0].fragment_count, 1);
}

#[test]
fn nested_float_fragment_budget_returns_a_layout_error() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::{LayoutError, PageBox};

    let (mut doc, _, _) = nested_flex_float_fixture("row", "horizontal-tb", 1);
    doc.fragment_tree.limit = 8;
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 800.0;
    page.height = 600.0;

    assert!(matches!(
        layout_single_page(&mut doc, &cascade, page),
        Err(LayoutError::FragmentLimitExceeded { limit: 8 })
    ));
    assert_eq!(doc.fragment_tree.fragments.len(), 8);
}

#[test]
fn zero_fragment_budget_rejects_the_first_multicol_fragment() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::{LayoutError, PageBox};

    let (mut doc, _, _) = nested_flex_float_fixture("row", "horizontal-tb", 160);
    doc.fragment_tree.limit = 0;
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 800.0;
    page.height = 600.0;

    assert!(matches!(
        layout_single_page(&mut doc, &cascade, page),
        Err(LayoutError::FragmentLimitExceeded { limit: 0 })
    ));
    assert!(doc.fragment_tree.fragments.is_empty());
}

#[test]
fn constrained_chain_budget_rejects_before_installing_partial_origins() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::{LayoutError, PageBox};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;margin:0;font:20px/20px sans-serif"),
    );
    let mc = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px;column-count:2;column-gap:20px;orphans:1;widows:1"),
    );
    let wrapper = doc.append_element(Some(mc), "div", Some("display:block;width:80px"));
    let paragraph = doc.append_element(Some(wrapper), "p", Some("display:block;margin:0"));
    for (index, letter) in ["A", "B", "C", "D"].into_iter().enumerate() {
        if index > 0 {
            doc.append_element(Some(paragraph), "br", None::<&str>);
        }
        doc.append_text(paragraph, letter);
    }
    doc.fragment_tree.limit = 6;
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 180.0;
    page.height = 160.0;
    assert!(matches!(
        layout_single_page(&mut doc, &cascade, page),
        Err(LayoutError::FragmentLimitExceeded { limit: 6 })
    ));
    assert!(doc.fragment_tree.fragments.is_empty());
    assert!(
        !doc.nodes[paragraph]
            .ifc
            .as_ref()
            .unwrap()
            .multicol_fragment_origins_recorded
    );
}

#[test]
fn wrapped_paragraphs_stop_when_the_fragment_budget_is_exhausted() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::{LayoutError, PageBox};

    let mut saw_limit_error = false;
    let mut saw_success = false;
    for limit in 1..=24 {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;margin:0;font:20px/20px sans-serif"),
        );
        let mc = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:200px;column-count:2;column-gap:0"),
        );
        let list = doc.append_element(Some(mc), "div", Some("display:block;margin:0"));
        for letter in ["A", "B"] {
            let item = doc.append_element(Some(list), "div", Some("display:block;margin:0"));
            for index in 0..4 {
                if index > 0 {
                    doc.append_element(Some(item), "br", None::<&str>);
                }
                doc.append_text(item, letter);
            }
        }
        doc.fragment_tree.limit = limit;
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        let mut page = PageBox::new();
        page.width = 200.0;
        page.height = 200.0;

        let result = layout_single_page(&mut doc, &cascade, page);
        if matches!(result, Err(LayoutError::FragmentLimitExceeded { .. })) {
            saw_limit_error = true;
            assert_eq!(doc.fragment_tree.fragments.len(), limit);
        } else {
            assert!(result.is_ok(), "{result:?}");
            saw_success = true;
        }
    }
    assert!(saw_limit_error && saw_success);
}

#[test]
fn nested_multicol_child_stops_when_the_shared_fragment_budget_is_exhausted() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::{LayoutError, PageBox};

    let mut saw_limit_error = false;
    for limit in [1, 2, 3, 4, 5, 6, 8, 12, 16, 24, 32, 64] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", None::<&str>);
        let outer = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:300px;columns:2;max-height:80px"),
        );
        let inner = doc.append_element(
            Some(outer),
            "div",
            Some("display:block;width:200px;columns:2;max-height:80px"),
        );
        let flex = doc.append_element(Some(inner), "div", Some("display:flex;flex-direction:row"));
        let item = doc.append_element(Some(flex), "div", None::<&str>);
        doc.append_element(
            Some(item),
            "div",
            Some("float:left;width:100px;height:500px"),
        );
        doc.fragment_tree.limit = limit;
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        let mut page = PageBox::new();
        page.width = 800.0;
        page.height = 600.0;

        let result = layout_single_page(&mut doc, &cascade, page);
        if matches!(result, Err(LayoutError::FragmentLimitExceeded { .. })) {
            saw_limit_error = true;
            assert_eq!(doc.fragment_tree.fragments.len(), limit);
        } else {
            assert!(result.is_ok(), "{result:?}");
            assert!(doc.fragment_tree.fragments.len() <= limit);
        }
    }
    assert!(saw_limit_error);
}

#[test]
fn nested_float_fragment_budget_accumulates_across_items() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::{LayoutError, PageBox};

    let (mut doc, multicol, _) = nested_flex_float_fixture("row", "horizontal-tb", 160);
    let body = doc.parent_of(multicol).expect("body");
    let mut siblings = Vec::new();
    for _ in 0..8 {
        let sibling = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:300px;columns:100px auto;max-height:160px"),
        );
        siblings.push(sibling);
        let flex = doc.append_element(
            Some(sibling),
            "div",
            Some("display:flex;flex-direction:row"),
        );
        let item = doc.append_element(Some(flex), "div", None::<&str>);
        doc.append_element(
            Some(item),
            "div",
            Some("float:left;width:100px;height:500px"),
        );
    }
    doc.fragment_tree.limit = 16;
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 800.0;
    page.height = 600.0;

    let result = layout_single_page(&mut doc, &cascade, page);
    assert!(
        matches!(
            result,
            Err(LayoutError::FragmentLimitExceeded { limit: 16 })
        ),
        "result: {result:?}, fragments: {}",
        doc.fragment_tree.fragments.len()
    );
    assert_eq!(doc.fragment_tree.fragments.len(), 16);
    assert!(
        doc.fragment_tree
            .fragments
            .iter()
            .any(|fragment| siblings.contains(&fragment.node_id))
    );
    let source_count = doc
        .fragment_tree
        .fragments
        .iter()
        .map(|fragment| fragment.node_id)
        .collect::<std::collections::HashSet<_>>()
        .len();
    assert!(
        source_count > 2,
        "fragments must span multiple source nodes"
    );
}

#[test]
fn relayout_nested_flex_float_replaces_old_fragment_records() {
    let (mut doc, multicol, second_float) = nested_flex_float_fixture("row", "horizontal-tb", 160);
    layout_nested_flex_float_fixture(&mut doc);
    let first: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == second_float)
        .copied()
        .collect();
    assert!(!first.is_empty(), "the first layout records the float");

    doc.set_element_inline_style(
        multicol,
        Some(
            "display:block;width:300px;columns:100px auto;max-height:120px;border:3px solid pink"
                .into(),
        ),
    );
    layout_nested_flex_float_fixture(&mut doc);
    let second: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == second_float)
        .copied()
        .collect();

    assert!(!second.is_empty(), "the second layout records the float");
    assert_ne!(first, second, "the second pass replaces old placements");
}

#[test]
fn relayout_nested_flex_float_scope_is_row_only() {
    let (mut row_doc, _, row_float) = nested_flex_float_fixture("row", "horizontal-tb", 160);
    layout_nested_flex_float_fixture(&mut row_doc);
    assert!(
        row_doc
            .fragment_tree
            .fragments
            .iter()
            .any(|fragment| fragment.node_id == row_float)
    );

    for (direction, writing_mode) in [("column", "horizontal-tb"), ("row", "vertical-rl")] {
        let (mut doc, multicol, second_float) =
            nested_flex_float_fixture(direction, writing_mode, 160);
        layout_nested_flex_float_fixture(&mut doc);
        if writing_mode != "horizontal-tb" {
            assert_eq!(
                doc.nodes[multicol].authored_writing_mode,
                Some(raikiri_style::property::WritingMode::VerticalRl)
            );
        }
        assert!(
            !doc.fragment_tree
                .fragments
                .iter()
                .any(|fragment| fragment.node_id == second_float),
            "float fragments should be scoped out for flex-direction:{direction}, writing-mode:{writing_mode}"
        );
    }
}

fn nested_flex_float_fixture(
    flex_direction: &str,
    writing_mode: &str,
    max_height: u16,
) -> (Document, usize, usize) {
    let mut doc = Document::new();
    let html_style =
        (writing_mode != "horizontal-tb").then(|| format!("writing-mode:{writing_mode}"));
    let html = doc.append_element(Some(0), "html", html_style.as_deref());
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let multicol_writing_mode = if writing_mode == "horizontal-tb" {
        String::new()
    } else {
        format!(";writing-mode:{writing_mode}")
    };
    let multicol = doc.append_element(
        Some(body),
        "div",
        Some(format!(
            "display:block;width:300px;columns:100px auto;max-height:{max_height}px;border:3px solid pink{multicol_writing_mode}"
        )),
    );
    let flex = doc.append_element(
        Some(multicol),
        "div",
        Some(format!("display:flex;flex-direction:{flex_direction}")),
    );
    let flex_item = doc.append_element(
        Some(flex),
        "div",
        Some("border:4px solid teal;outline:4px solid blue"),
    );
    doc.append_element(
        Some(flex_item),
        "div",
        Some("float:left;border:3px solid black;height:500px;width:100px;background:yellow"),
    );
    doc.append_element(Some(flex_item), "br", None::<&str>);
    let second_float = doc.append_element(
        Some(flex_item),
        "div",
        Some("float:left;background:cyan;width:100px"),
    );
    doc.append_element(
        Some(second_float),
        "div",
        Some("height:30px;width:30px;background:purple;display:inline-block"),
    );
    (doc, multicol, second_float)
}

fn layout_nested_flex_float_fixture(doc: &mut Document) {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let rules = build_rule_tree(doc);
    let cascade = cascade(doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    layout_single_page(doc, &cascade, page).expect("layout Ok");
}

#[test]
fn max_height_multicol_fragment_does_not_expand_to_float_overflow() {
    let (mut doc, multicol, _) = nested_flex_float_fixture("row", "horizontal-tb", 160);
    layout_nested_flex_float_fixture(&mut doc);

    let fragment = doc
        .fragment_tree
        .fragments
        .iter()
        .find(|fragment| fragment.node_id == multicol)
        .expect("multicol fragment");
    assert!(
        fragment.rect.height <= 166.0,
        "max-height:160px plus 3px borders must bound the fragment, got {}",
        fragment.rect.height
    );
}

fn break_flow_positions(edge: &str, before: bool, height: u32) -> Vec<(f32, f32, f32)> {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let columns = doc.append_element(
        Some(body),
        "div",
        Some(&format!(
            "display:block;columns:2;column-fill:auto;column-gap:0;width:100px;height:{height}px"
        )),
    );
    let mut boxes = Vec::new();
    for index in 0..4 {
        let edge = if index == if before { 3 } else { 2 } {
            edge
        } else {
            ""
        };
        boxes.push(doc.append_element(
            Some(columns),
            "div",
            Some(&format!(
                "display:block;height:50px;break-inside:avoid;{edge}"
            )),
        ));
    }
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    let mut page = raikiri_traits::PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    super::super::layout_single_page(&mut doc, &cascade, page).unwrap();
    boxes
        .into_iter()
        .map(|id| {
            let layout = doc.nodes[id].layout;
            (layout.location.x, layout.location.y, layout.size.width)
        })
        .collect()
}

#[test]
fn before_avoid_moves_a_connected_run_between_columns() {
    assert_eq!(
        break_flow_positions("break-before:avoid", true, 160),
        vec![
            (0.0, 0.0, 50.0),
            (0.0, 50.0, 50.0),
            (50.0, 0.0, 50.0),
            (50.0, 50.0, 50.0)
        ]
    );
}

#[test]
fn after_avoid_moves_a_connected_run_between_columns() {
    assert_eq!(
        break_flow_positions("break-after:avoid", false, 160),
        vec![
            (0.0, 0.0, 50.0),
            (0.0, 50.0, 50.0),
            (50.0, 0.0, 50.0),
            (50.0, 50.0, 50.0)
        ]
    );
}

#[test]
fn column_specific_avoid_moves_a_connected_run_between_columns() {
    assert_eq!(
        break_flow_positions("break-before:avoid-column", true, 160),
        vec![
            (0.0, 0.0, 50.0),
            (0.0, 50.0, 50.0),
            (50.0, 0.0, 50.0),
            (50.0, 50.0, 50.0)
        ]
    );
}

#[test]
fn always_forces_the_innermost_column_without_a_page_break() {
    assert_eq!(
        break_flow_positions("break-after:always", false, 250),
        vec![
            (0.0, 0.0, 50.0),
            (0.0, 50.0, 50.0),
            (0.0, 100.0, 50.0),
            (50.0, 0.0, 50.0)
        ]
    );
}

#[test]
fn column_forces_a_boundary_even_when_the_current_column_has_room() {
    assert_eq!(
        break_flow_positions("break-after:column", false, 250),
        vec![
            (0.0, 0.0, 50.0),
            (0.0, 50.0, 50.0),
            (0.0, 100.0, 50.0),
            (50.0, 0.0, 50.0)
        ]
    );
}

fn lineless_fixture(container_css: &str, children_css: &[&str]) -> (Document, usize, Vec<usize>) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(Some(body), "div", Some(container_css));
    let children = children_css
        .iter()
        .map(|css| doc.append_element(Some(parent), "div", Some(*css)))
        .collect();
    layout_nested_flex_float_fixture(&mut doc);
    (doc, parent, children)
}

fn wrapped_lineless_fixture(wrapper_css: &str) -> (Document, usize, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;columns:4;column-gap:0"),
    );
    let wrapper_style = format!("display:block;{wrapper_css}");
    let wrapper = doc.append_element(Some(parent), "div", Some(&wrapper_style));
    let child = doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;width:25px;height:120px"),
    );
    layout_nested_flex_float_fixture(&mut doc);
    (doc, parent, child)
}

fn nested_wrapped_lineless_fixture() -> (Document, usize, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;columns:4;column-gap:0"),
    );
    let wrapper = doc.append_element(Some(parent), "div", Some("display:flow-root"));
    let spanner = doc.append_element(Some(wrapper), "div", Some("display:block;column-span:all"));
    let child = doc.append_element(
        Some(spanner),
        "div",
        Some("display:block;width:25px;height:400px"),
    );
    layout_nested_flex_float_fixture(&mut doc);
    (doc, parent, child)
}

fn fragment_rects(doc: &Document, node: usize) -> Vec<(usize, f32, f32, f32)> {
    doc.fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == node)
        .map(|fragment| {
            (
                fragment.fragmentainer,
                fragment.rect.x,
                fragment.rect.y,
                fragment.rect.height,
            )
        })
        .collect()
}

#[test]
fn a_block_without_lines_is_sliced_into_definite_height_columns() {
    let (doc, _, children) = lineless_fixture(
        "display:block;width:100px;height:100px;columns:4;column-gap:0;column-fill:auto",
        &["display:block;height:400px"],
    );
    assert_eq!(
        fragment_rects(&doc, children[0]),
        vec![
            (0, 0.0, 0.0, 100.0),
            (1, 25.0, 0.0, 100.0),
            (2, 50.0, 0.0, 100.0),
            (3, 75.0, 0.0, 100.0)
        ]
    );
}

#[test]
fn a_flex_container_without_lines_is_sliced_with_its_items() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:100px;columns:4;column-gap:0;column-fill:auto"),
    );
    let flex = doc.append_element(
        Some(parent),
        "div",
        Some("display:flex;width:25px;height:400px"),
    );
    let item = doc.append_element(Some(flex), "div", Some("display:block;width:25px"));
    layout_nested_flex_float_fixture(&mut doc);
    // Each piece is the whole container, moved up by what the earlier
    // pieces show and clipped to its column. The items are not cut apart:
    // they paint with the container, at the place layout gave them in it.
    assert_eq!(
        fragment_rects(&doc, flex),
        vec![
            (0, 0.0, 0.0, 400.0),
            (1, 25.0, -100.0, 400.0),
            (2, 50.0, -200.0, 400.0),
            (3, 75.0, -300.0, 400.0)
        ]
    );
    assert!(fragment_rects(&doc, item).is_empty());
    assert_eq!(doc.nodes[item].layout.size.height, 400.0);
    assert_eq!(doc.nodes[item].layout.location.y, 0.0);
}

#[test]
fn a_flex_container_whose_boxes_reach_past_it_once_laid_out_continues_them_or_stays_one_box() {
    let sliced = vec![(0, 0.0, 0.0, 150.0), (1, 100.0, -100.0, 150.0)];
    let fragments = |flex: &str, item: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some(
                "display:block;width:200px;height:100px;columns:2;column-gap:0;\
                 column-fill:auto",
            ),
        );
        let flex = doc.append_element(Some(parent), "div", Some(flex));
        doc.append_element(Some(flex), "div", Some(item));
        layout_nested_flex_float_fixture(&mut doc);
        fragment_rects(&doc, flex)
    };
    let sized = "display:flex;height:150px";
    let relative = "display:flex;height:150px;position:relative";
    // An item taller than the container continues in the columns after the
    // container's last piece, in pieces of its own that show only what
    // overflows it.
    assert_eq!(
        fragments(sized, "display:block;width:10px;height:250px"),
        vec![
            (0, 0.0, 0.0, 150.0),
            (1, 100.0, -100.0, 150.0),
            (2, 200.0, -200.0, 150.0)
        ]
    );
    // Before layout there is no geometry to tell that a box starts above the
    // block start of the container, so the container starts out as
    // sliceable. Once its boxes are laid out it is left to the other
    // strategies, and no piece of it shows what the first one does. Likewise
    // an absolutely positioned box that reaches past its block end.
    assert!(
        fragments(
            sized,
            "display:block;width:10px;height:100px;margin-top:-20px"
        )
        .is_empty()
    );
    assert_ne!(
        fragments(
            relative,
            "display:block;position:absolute;top:0;height:250px"
        ),
        sliced
    );
    assert_ne!(
        fragments(
            relative,
            "display:block;position:absolute;top:-50px;height:100px"
        ),
        sliced
    );
    // An item that stays inside the container is sliced with it.
    assert_eq!(
        fragments(sized, "display:block;width:10px;height:100px"),
        sliced
    );
    assert_eq!(
        fragments(
            relative,
            "display:block;position:absolute;top:0;height:100px"
        ),
        sliced
    );
}

#[test]
fn content_overflowing_a_flex_container_into_more_columns_than_the_budget_is_a_layout_error() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::{LayoutError, PageBox};

    // The item reaches through a hundred thousand columns of 10px, which the
    // pieces that show it would need one fragment each for.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:10px;columns:2;column-gap:0;column-fill:auto"),
    );
    let flex = doc.append_element(Some(parent), "div", Some("display:flex;height:10px"));
    doc.append_element(
        Some(flex),
        "div",
        Some("display:block;width:10px;height:1000000px"),
    );
    doc.fragment_tree.limit = 64;
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    assert!(matches!(
        layout_single_page(&mut doc, &cascade, page),
        Err(LayoutError::FragmentLimitExceeded { limit: 64 })
    ));
}

#[test]
fn a_flex_container_whose_overflow_holds_boxes_that_move_at_breaks_stays_one_box() {
    let fragments = |items: &[&str]| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some(
                "display:block;width:200px;height:100px;columns:2;column-gap:0;\
                 column-fill:auto",
            ),
        );
        let flex = doc.append_element(Some(parent), "div", Some("display:flex;height:70px"));
        for item in items {
            doc.append_element(Some(flex), "div", Some(*item));
        }
        layout_nested_flex_float_fixture(&mut doc);
        fragment_rects(&doc, flex)
    };
    // A box kept whole inside the overflow would move at the column ends
    // that cut the overflow, and a forced break between items cuts the
    // container into parts, neither of which the pieces of the overflow
    // follow, so the container is left to the other strategies.
    assert!(
        fragments(&[
            "display:block;width:10px;height:140px",
            "display:block;width:10px;height:30px;contain:size",
        ])
        .is_empty()
    );
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:100px;columns:2;column-gap:0;column-fill:auto"),
    );
    let flex = doc.append_element(
        Some(parent),
        "div",
        Some("display:flex;flex-direction:column"),
    );
    let item = doc.append_element(
        Some(flex),
        "div",
        Some("display:block;width:10px;height:30px"),
    );
    doc.append_element(
        Some(item),
        "div",
        Some("display:block;width:10px;height:140px"),
    );
    doc.append_element(
        Some(flex),
        "div",
        Some("display:block;width:10px;height:30px;break-before:column"),
    );
    layout_nested_flex_float_fixture(&mut doc);
    assert!(fragment_rects(&doc, flex).is_empty());
}

#[test]
fn a_flex_container_judged_by_an_earlier_layout_is_judged_again_on_the_next() {
    let sliced = vec![(0, 0.0, 0.0, 150.0), (1, 100.0, -100.0, 150.0)];
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:100px;columns:2;column-gap:0;column-fill:auto"),
    );
    let flex = doc.append_element(Some(parent), "div", Some("display:flex;height:150px"));
    let above = "display:block;width:10px;height:100px;margin-top:-20px";
    let item = doc.append_element(Some(flex), "div", Some(above));
    layout_nested_flex_float_fixture(&mut doc);
    assert!(fragment_rects(&doc, flex).is_empty());
    // The boxes are laid out again before the container is judged on the
    // geometry, so what the earlier layout left behind does not decide it.
    doc.set_element_inline_style(item, Some("display:block;width:10px;height:100px".into()));
    layout_nested_flex_float_fixture(&mut doc);
    assert_eq!(fragment_rects(&doc, flex), sliced);
    // And the other way round.
    doc.set_element_inline_style(item, Some(above.into()));
    layout_nested_flex_float_fixture(&mut doc);
    assert!(fragment_rects(&doc, flex).is_empty());
}

#[test]
fn the_clip_of_a_sliced_flex_container_admits_what_reaches_past_it_inline() {
    let clips = |item: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some(
                "display:block;width:200px;height:100px;columns:2;column-gap:0;\
                 column-fill:auto",
            ),
        );
        let flex = doc.append_element(
            Some(parent),
            "div",
            Some("display:flex;height:150px;position:relative"),
        );
        doc.append_element(Some(flex), "div", Some(item));
        layout_nested_flex_float_fixture(&mut doc);
        doc.fragment_tree
            .fragments
            .iter()
            .filter(|fragment| fragment.node_id == flex)
            .map(|fragment| {
                let clip = fragment
                    .fragmentainer_clip
                    .expect("a sliced box is clipped");
                (clip.rect.x - fragment.rect.x, clip.rect.width)
            })
            .collect::<Vec<_>>()
    };
    let held = "display:block;position:absolute;top:0;height:150px;width:100px";
    // The box reaches 80px past the column, so each clip is as wide as the
    // box ends: 100px for the column and the rest for the box.
    assert_eq!(
        clips(&format!("{held};left:80px")),
        vec![(0.0, 180.0), (0.0, 180.0)]
    );
    // Past the start of the column.
    assert_eq!(
        clips(&format!("{held};left:-30px")),
        vec![(-30.0, 130.0), (-30.0, 130.0)]
    );
    // A box inside the column leaves the clip at the column.
    assert_eq!(
        clips(&format!("{held};left:0")),
        vec![(0.0, 100.0), (0.0, 100.0)]
    );
    // A box placed by a percentage is measured against the column, not
    // against the container the document was first laid out in (200px wide).
    assert_eq!(
        clips("display:block;position:absolute;top:0;height:150px;width:50px;left:100%"),
        vec![(0.0, 150.0), (0.0, 150.0)]
    );
}

#[test]
fn a_flex_container_is_judged_by_the_size_it_has_in_a_column() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:100px;columns:2;column-gap:0;column-fill:auto"),
    );
    // The two items share a row at the width of the container, 200px, and
    // wrap into two rows at the width of a column, 100px.
    let flex = doc.append_element(
        Some(parent),
        "div",
        Some("display:flex;flex-wrap:wrap;align-content:flex-start"),
    );
    for _ in 0..2 {
        doc.append_element(
            Some(flex),
            "div",
            Some("display:block;width:60px;height:80px"),
        );
    }
    layout_nested_flex_float_fixture(&mut doc);
    // The second row lies inside the container once it has its height of
    // 160px, so the container is sliced rather than left to the other
    // strategies for reaching past the 80px of the first layout.
    assert_eq!(
        fragment_rects(&doc, flex),
        vec![(0, 0.0, 0.0, 160.0), (1, 100.0, -100.0, 160.0)]
    );
}

#[test]
fn a_no_break_space_gives_a_flex_item_a_line() {
    let fragments = |text: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:200px;height:100px;columns:2;column-gap:0;column-fill:auto"),
        );
        let flex = doc.append_element(Some(parent), "div", Some("display:flex;height:150px"));
        let item = doc.append_element(
            Some(flex),
            "div",
            Some("display:block;width:10px;height:100px"),
        );
        doc.append_text(item, text);
        layout_nested_flex_float_fixture(&mut doc);
        fragment_rects(&doc, flex)
    };
    // White space that collapses leaves the item without a line.
    assert_eq!(
        fragments(" "),
        vec![(0, 0.0, 0.0, 150.0), (1, 100.0, -100.0, 150.0)]
    );
    // A no-break space renders, so the item has a line to break between and
    // the container is left to the other strategies.
    assert!(fragments("\u{a0}").is_empty());
}

#[test]
fn a_grid_item_whose_paragraph_clones_its_decorations_keeps_the_other_strategies() {
    let supported = |paragraph: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;height:100px;columns:2;column-gap:0;column-fill:auto"),
        );
        let grid = doc.append_element(Some(parent), "div", Some("display:grid"));
        let item = doc.append_element(Some(grid), "div", Some("display:block"));
        let paragraph = doc.append_element(Some(item), "div", Some(paragraph));
        doc.append_text(paragraph, "aa aa aa aa");
        layout_nested_flex_float_fixture(&mut doc);
        with_bridged_session(&mut doc, |session| {
            lineless::supported_with_wrappers(session, parent)
        })
        .is_some()
    };
    assert!(supported("display:block;padding-top:5px"));
    // A cut inside the paragraph repeats its padding in the next column,
    // which a translated copy of the whole item does not.
    assert!(!supported(
        "display:block;padding-top:5px;box-decoration-break:clone"
    ));
}

#[test]
fn a_printed_scroll_container_is_sliced_only_around_plain_blocks() {
    // A printed scroll container with `style` around `content`, given as
    // `(style, text)` pairs of blocks, and whether the stream slices it.
    let sliced = |style: &str, content: &[(&str, Option<&str>)]| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:200px;height:100px;columns:2;column-gap:0;column-fill:auto"),
        );
        let scroller = doc.append_element(Some(parent), "div", Some(style));
        doc.append_text(scroller, " ");
        for (css, text) in content {
            let held = doc.append_element(Some(scroller), "div", Some(*css));
            if let Some(text) = text {
                doc.append_text(held, *text);
            }
        }
        layout_nested_flex_float_fixture(&mut doc);
        with_bridged_session(&mut doc, |session| {
            lineless::is_sliced_clipping_box(session, scroller)
        })
    };
    let scroller = "display:block;overflow:hidden;height:80px";
    // White space and a box that is not rendered leave plain blocks.
    assert!(sliced(
        scroller,
        &[("display:none", None), ("display:block;height:300px", None)]
    ));
    // Lines inside it would be cut through.
    assert!(!sliced(scroller, &[("display:block", Some("aa"))]));
    // A sticky one is placed apart from the flow.
    assert!(!sliced(
        "display:block;overflow:hidden;height:80px;position:sticky;top:0",
        &[("display:block;height:300px", None)]
    ));
}

#[test]
fn a_printed_scroll_container_leaves_its_whole_placement_only_for_lines_that_go_on() {
    // A scroll container with `style` around a block of two lines, one of
    // them after `inline`, in printed or shown columns, and whether the
    // stream places it whole.
    let whole = |style: &str, inline: Option<&str>, media| {
        let mut doc = Document::new();
        doc.set_fragmentation_media(media);
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:200px;height:100px;columns:2;column-gap:0;column-fill:auto"),
        );
        let scroller = doc.append_element(Some(parent), "div", Some(style));
        let held = doc.append_element(Some(scroller), "div", Some("display:block"));
        doc.append_text(held, "a");
        doc.append_element(Some(held), "br", None::<&str>);
        if let Some(css) = inline {
            doc.append_element(Some(held), "span", Some(css));
        }
        doc.append_text(held, "a");
        layout_nested_flex_float_fixture(&mut doc);
        with_bridged_session(&mut doc, |session| {
            lineless::is_monolithic_scroll_box(session, scroller)
        })
    };
    let print = raikiri_style::MediaType::Print;
    let plain = "display:block;overflow:hidden;height:80px";
    // Printed columns break it between its lines, and each piece clips
    // them; on screen it stays whole.
    assert!(!whole(plain, None, print));
    assert!(whole(plain, None, raikiri_style::MediaType::Screen));
    // An inline box in its lines may be one a column end does not cut.
    assert!(whole(
        plain,
        Some("display:inline-block;width:10px;height:10px"),
        print
    ));
    // The strategies that break between lines keep them in the first piece
    // of a box with block margins, padding or border, one that an offset
    // moves, or one whose height its minimum or its aspect ratio sets, where
    // its clip would hide those past a column end.
    for extra in [
        "padding-top:4px",
        "border-bottom:2px solid",
        "margin-top:8px",
        "position:relative",
        "min-height:10px",
        "display:flow-root",
    ] {
        assert!(whole(&format!("{plain};{extra}"), None, print), "{extra}");
    }
    assert!(whole(
        "display:block;overflow:hidden;width:100px;aspect-ratio:2",
        None,
        print
    ));
}

#[test]
fn only_a_table_whose_breaks_match_a_whole_layout_is_sliced() {
    // A table of one row of 150px whose cell holds `content`.
    let supported_in_row = |table: &str, row: &str, cell: &str, content: Option<&str>| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;height:100px;columns:2;column-gap:0"),
        );
        let table = doc.append_element(Some(parent), "div", Some(table));
        let row = doc.append_element(Some(table), "div", Some(row));
        let cell = doc.append_element(Some(row), "div", Some(cell));
        // Each `|` in `content` nests the next box in the one before it.
        let mut holder = cell;
        for css in content.into_iter().flat_map(|content| content.split('|')) {
            holder = doc.append_element(Some(holder), "div", Some(css));
        }
        layout_nested_flex_float_fixture(&mut doc);
        with_bridged_session(&mut doc, |session| {
            lineless::supported_with_wrappers(session, parent)
        })
        .is_some()
    };
    let row = "display:table-row;height:150px";
    let supported = |table: &str, cell: &str, content: Option<&str>| {
        supported_in_row(table, row, cell, content)
    };
    let table = "display:table;width:100%;border-spacing:0";
    let cell = "display:table-cell";
    assert!(supported(table, cell, None));
    // A break between rows drops the vertical border spacing there, unless
    // the borders collapse, which leaves no spacing.
    assert!(!supported(
        "display:table;width:100%;border-spacing:2px",
        cell,
        None
    ));
    assert!(!supported(
        "display:table;width:100%;border-spacing:0 2px",
        cell,
        None
    ));
    assert!(supported(
        "display:table;width:100%;border-spacing:2px 0",
        cell,
        None
    ));
    assert!(supported(
        "display:table;width:100%;border-collapse:collapse",
        cell,
        None
    ));
    // Block borders of a cell, and content that its alignment moves.
    assert!(!supported(
        table,
        "display:table-cell;border-top:2px solid",
        None
    ));
    assert!(!supported(
        table,
        "display:table-cell;border-bottom:2px solid",
        None
    ));
    assert!(supported(table, "display:table-cell;padding:5px", None));
    assert!(supported(
        table,
        "display:table-cell;border-left:2px solid",
        None
    ));
    let held = Some("display:block;height:30px");
    assert!(!supported(table, cell, held));
    assert!(!supported(
        table,
        "display:table-cell;vertical-align:middle",
        held
    ));
    assert!(supported(
        table,
        "display:table-cell;vertical-align:top",
        held
    ));
    // The block borders of a table that collapses its borders, and those of
    // its rows, collapse with those of the cells. A table that keeps its
    // borders apart is cut with its own.
    assert!(!supported(
        "display:table;width:100%;border-collapse:collapse;border-top:2px solid",
        cell,
        None
    ));
    assert!(supported(
        "display:table;width:100%;border-spacing:0;border-top:2px solid",
        cell,
        None
    ));
    assert!(!supported_in_row(
        table,
        "display:table-row;height:150px;border-bottom:2px solid",
        cell,
        None
    ));
    // The static position of an absolutely positioned box in a cell follows
    // its alignment too.
    let absolute = Some("position:absolute;width:10px;height:10px");
    assert!(!supported(
        table,
        "display:table-cell;position:relative",
        absolute
    ));
    // A box of a size of its own in a cell may hold boxes that overflow
    // it: the pieces of the table show them in the columns they reach, as
    // Chromium does. Whether they reach past the table is checked once the
    // table is laid out.
    let top = "display:table-cell;vertical-align:top";
    for (held, sliced) in [
        ("display:block;height:30px|display:block;height:60px", true),
        (
            "display:block;max-height:30px|display:block;height:60px",
            true,
        ),
        ("display:block;height:30px", true),
        ("display:block|display:block;height:60px", true),
    ] {
        assert_eq!(supported(table, top, Some(held)), sliced, "{held}");
    }
    // An atomic inline in a cell may reach past its line, which the other
    // strategies handle, so it keeps the table with them, as does an
    // offset row.
    assert!(!supported(
        table,
        "display:table-cell;vertical-align:top",
        Some("display:inline-block;height:10px;width:10px")
    ));
    assert!(!supported_in_row(
        table,
        "display:table-row;height:150px;position:relative;top:5px",
        "display:table-cell;vertical-align:top",
        Some("display:inline-block;height:10px;width:10px")
    ));
}

#[test]
fn only_a_flex_container_of_empty_boxes_with_a_block_size_is_sliced() {
    let supported = |flex: &str, held: &[&str], outermost: bool| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;height:100px;columns:2;column-gap:0"),
        );
        let flex = doc.append_element(Some(parent), "div", Some(flex));
        for css in held {
            doc.append_element(Some(flex), "div", Some(*css));
        }
        layout_nested_flex_float_fixture(&mut doc);
        with_bridged_session(&mut doc, |session| {
            if outermost {
                lineless::supported_with_wrappers(session, parent)
            } else {
                lineless::supported(session, parent, true)
            }
        })
        .is_some()
    };
    let sized = "display:flex;height:150px";
    let item = "display:block;width:10px";
    assert!(supported(sized, &[item, item], true));
    // A block size may come from a box the container holds instead.
    assert!(supported(
        "display:flex",
        &["display:block;width:10px;height:150px"],
        true
    ));
    // The container has no block size to slice.
    assert!(!supported("display:flex", &[item], true));
    // A nested multicol container leaves the container to its other
    // strategies.
    assert!(!supported(sized, &[item], false));
    // A box the container holds that breaks, clips or paints on its own
    // terms.
    // A forced column break before or after a flex item falls between the
    // items, or before or after the container.
    for held in [
        "display:block;width:10px;height:150px;break-before:column",
        "display:block;width:10px;height:150px;break-after:column",
    ] {
        assert!(supported("display:flex", &[held], true), "{held}");
        // A container with a block size of its own would not grow with the
        // items that a break moves down.
        assert!(!supported(sized, &[held], true), "{held}");
        // Nor would a box placed against its bottom, or the paint of an
        // item moved by a relative offset, follow them.
        assert!(!supported(
            "display:flex;position:relative",
            &[
                held,
                "display:block;position:absolute;bottom:0;width:10px;height:10px"
            ],
            true
        ));
        assert!(!supported(
            "display:flex",
            &[
                held,
                "display:block;position:relative;top:5px;width:10px;height:10px"
            ],
            true
        ));
    }
    // A box that a negative margin pulls up over the one before it would
    // stay on the wrong side of the break.
    for pulled in [["", "margin-top:-20px"], ["margin-bottom:-35px", ""]] {
        assert!(!supported(
            "display:flex;flex-direction:column",
            &[
                &format!("display:block;width:10px;height:150px;{}", pulled[0]),
                &format!(
                    "display:block;width:10px;height:20px;break-before:column;{}",
                    pulled[1]
                ),
            ],
            true
        ));
    }
    // A percentage gap resolves against a block size the style fixes; one
    // that the items grow leaves its used size unknown.
    let tall = "display:block;width:10px;height:150px";
    assert!(!supported(
        "display:flex;flex-direction:column;row-gap:10%",
        &[tall, item],
        true
    ));
    assert!(supported(
        "display:flex;flex-direction:column;row-gap:10%;height:150px",
        &[item, item],
        true
    ));
    // A box placed from the top stays where it is.
    assert!(supported(
        "display:flex;position:relative",
        &[
            "display:block;width:10px;height:150px;break-after:column",
            "display:block;position:absolute;top:5px;width:10px;height:10px"
        ],
        true
    ));
    // A box that avoids breaks inside it moves whole to the next column.
    assert!(supported(
        sized,
        &["display:block;break-inside:avoid"],
        true
    ));
    for held in [
        // A break avoided before the first item is one before the container.
        "display:block;break-before:avoid",
        // An absolutely positioned box whose containing block is outside
        // the container.
        "display:block;position:absolute",
        "display:block;float:left",
        "display:block;overflow:hidden",
        "display:inline-block",
        "display:block;columns:2",
        "display:block;transform:translateX(80px)",
        // What these paint reaches past the box, beyond the clip of a piece.
        "display:block;box-shadow:20px 0 0 red",
        "display:block;outline:4px solid blue",
        "display:block;filter:drop-shadow(20px 0 0 red)",
        // Block edges that repeat at each break.
        "display:block;border-top:5px solid red;border-bottom:5px solid red;\
         box-decoration-break:clone",
    ] {
        assert!(!supported(sized, &[held], true), "{held}");
    }
    // A grid container is sliced as a flex container is, held or holding,
    // but a forced break inside it stays with the other strategies.
    assert!(supported(sized, &["display:grid;width:10px"], true));
    assert!(supported("display:grid;height:150px", &[item], true));
    assert!(supported(
        "display:grid;grid-template-rows:150px",
        &["display:block"],
        true
    ));
    assert!(!supported(
        "display:grid",
        &["display:block;width:10px;height:150px;break-before:column"],
        true
    ));
    // Rows of a length give a grid a block size of its own; rows sized by
    // their content, a fraction or a percentage do not.
    for (grid, sized) in [
        ("display:grid;grid-template-rows:repeat(2, 30px)", true),
        ("display:grid;grid-auto-rows:30px", true),
        ("display:grid;grid-template-rows:auto 1fr", false),
        ("display:grid;grid-template-rows:50%", false),
    ] {
        assert_eq!(supported(grid, &["display:block"], true), sized, "{grid}");
    }
    // Implicit rows of a length size nothing without items to place in them.
    assert!(!supported("display:grid;grid-auto-rows:30px", &[], true));
    // Row gaps are truncated at a break, which slicing would not do, and a
    // zero row gap or a column gap alone leaves nothing to truncate.
    for (gap, sliced) in [
        ("row-gap:20px", false),
        ("row-gap:10%", false),
        ("row-gap:0", true),
        ("column-gap:20px", true),
    ] {
        let grid = format!("display:grid;height:150px;{gap}");
        assert_eq!(supported(&grid, &[item], true), sliced, "{gap}");
        let nested = format!("display:grid;width:10px;{gap}");
        assert_eq!(supported(sized, &[nested.as_str()], true), sliced, "{gap}");
    }
    // A background inside the box stays inside the clip, and so do block
    // edges that are cut with the box, or that have nothing to repeat.
    for held in [
        "display:block;width:10px;background-color:red",
        "display:block;width:10px;border-top:5px solid red;border-bottom:5px solid red",
        "display:block;width:10px;box-decoration-break:clone",
    ] {
        assert!(supported(sized, &[held], true), "{held}");
    }
    // The container itself.
    for flex in [
        "display:flex;height:150px;float:left",
        "display:flex;height:150px;position:relative;top:5px",
        "display:flex;height:150px;margin-left:5px",
        "display:flex;height:150px;transform:translateX(5px)",
        "display:flex;height:150px;box-shadow:20px 0 0 red",
        "display:flex;height:150px;outline:4px solid blue",
        "display:flex;height:150px;border-top:5px solid red;border-bottom:5px solid red;\
         box-decoration-break:clone",
    ] {
        assert!(!supported(flex, &[item], true), "{flex}");
    }
    // Whether the boxes stay inside the container is judged once they are laid
    // out (see `a_flex_container_whose_boxes_reach_past_it_once_laid_out_
    // stays_one_box`). Here the geometry is that of an earlier layout, or none,
    // so content that reaches past the container, or starts above it, does not
    // decide the strategy yet.
    let relative = "display:flex;height:150px;position:relative";
    for held in [
        "display:block;position:absolute;top:0;height:100px",
        "display:block;position:absolute;top:0;height:250px",
        "display:block;position:absolute;top:-50px;height:100px",
    ] {
        assert!(supported(relative, &[held], true), "{held}");
    }
    for held in [
        "display:block;width:10px;height:250px",
        "display:block;width:10px;height:100px;margin-top:-20px",
    ] {
        assert!(supported(sized, &[held], true), "{held}");
    }
    // Too many boxes to look through.
    let many = vec![item; 300];
    assert!(!supported(sized, &many, true));
}

#[test]
fn a_flex_container_that_holds_lines_is_not_sliced() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:100px;columns:2;column-gap:0"),
    );
    let flex = doc.append_element(Some(parent), "div", Some("display:flex;height:150px"));
    let item = doc.append_element(Some(flex), "div", Some("display:block;width:10px"));
    layout_nested_flex_float_fixture(&mut doc);
    let supported = |doc: &mut Document| {
        with_bridged_session(doc, |session| {
            lineless::supported_with_wrappers(session, parent)
        })
        .is_some()
    };
    assert!(supported(&mut doc));
    // Text that renders gives the item a line to break between.
    doc.append_text(item, "text");
    layout_nested_flex_float_fixture(&mut doc);
    assert!(!supported(&mut doc));
}

#[test]
fn hidden_boxes_and_blank_text_give_a_flex_container_no_lines() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:100px;columns:2;column-gap:0"),
    );
    let flex = doc.append_element(Some(parent), "div", Some("display:flex;height:150px"));
    doc.append_element(Some(flex), "div", Some("display:block;width:10px"));
    // A box that is not rendered holds nothing to break between, whatever
    // text it carries.
    let hidden = doc.append_element(Some(flex), "div", Some("display:none"));
    doc.append_text(hidden, "never shown");
    // White space between the items is not rendered in a flex container.
    doc.append_text(flex, " \n ");
    layout_nested_flex_float_fixture(&mut doc);
    let supported = |doc: &mut Document| {
        with_bridged_session(doc, |session| {
            lineless::supported_with_wrappers(session, parent)
        })
        .is_some()
    };
    assert!(supported(&mut doc));
    // Text that renders in the container itself is a line of its own.
    doc.append_text(flex, "text");
    layout_nested_flex_float_fixture(&mut doc);
    assert!(!supported(&mut doc));
}

#[test]
fn text_that_does_not_collapse_gives_a_flex_container_an_item_with_a_line() {
    let supported = |text: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;height:100px;columns:2;column-gap:0"),
        );
        let flex = doc.append_element(Some(parent), "div", Some("display:flex;height:150px"));
        doc.append_element(Some(flex), "div", Some("display:block;width:10px"));
        doc.append_text(flex, text);
        layout_nested_flex_float_fixture(&mut doc);
        with_bridged_session(&mut doc, |session| {
            lineless::supported_with_wrappers(session, parent)
        })
        .is_some()
    };
    // White space that collapses makes no item.
    assert!(supported(" \t\n\r\u{000c}"));
    // Any other white space renders, in an anonymous item of its own whose
    // line has no element above it to tell.
    assert!(!supported("\u{a0}"));
    assert!(!supported("\u{2003}"));
}

#[test]
fn blocks_without_lines_are_balanced_and_keep_break_avoidance() {
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:200px;columns:2;column-gap:0",
        &["display:block;height:150px", "display:block;height:50px"],
    );
    // 200px of content balances into two 100px columns.
    assert_eq!(doc.nodes[parent].layout.size.height, 100.0);
    assert_eq!(
        fragment_rects(&doc, children[0]),
        vec![(0, 0.0, 0.0, 100.0), (1, 100.0, 0.0, 50.0)]
    );
    assert_eq!(
        fragment_rects(&doc, children[1]),
        vec![(1, 100.0, 50.0, 50.0)]
    );

    let (doc, parent, children) = lineless_fixture(
        "display:block;width:300px;columns:3;column-gap:0",
        &[
            "display:block;height:40px;break-inside:avoid",
            "display:block;height:40px;break-inside:avoid",
        ],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 40.0);
    assert_eq!(
        fragment_rects(&doc, children[1]),
        vec![(1, 100.0, 0.0, 40.0)]
    );
}

#[test]
fn auto_height_columns_balance_lineless_blocks_inside_wrappers() {
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:100px;columns:4;column-gap:0",
        &["display:block;width:25px;height:120px"],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 30.0);
    assert_eq!(
        fragment_rects(&doc, children[0]),
        vec![
            (0, 0.0, 0.0, 30.0),
            (1, 25.0, 0.0, 30.0),
            (2, 50.0, 0.0, 30.0),
            (3, 75.0, 0.0, 30.0),
        ]
    );

    for wrapper_css in ["", "display:flow-root", "padding:2px 0"] {
        let (doc, parent, child) = wrapped_lineless_fixture(wrapper_css);
        let height = doc.nodes[parent].layout.size.height;
        assert!(
            height <= 34.0,
            "wrapper {wrapper_css:?} should balance to about one quarter of the block, got {height}"
        );
        let fragments = fragment_rects(&doc, child);
        assert_eq!(
            fragments
                .iter()
                .map(|fragment| fragment.0)
                .collect::<Vec<_>>(),
            vec![0, 1, 2, 3],
            "wrapper {wrapper_css:?} should split its child across all four columns: {fragments:?}"
        );
        assert_eq!(
            fragments.iter().map(|fragment| fragment.3).sum::<f32>(),
            120.0,
            "wrapper {wrapper_css:?} should preserve the child's full block size"
        );
    }

    for wrapper_css in [
        "break-inside:avoid",
        "padding:2px 0;box-decoration-break:clone",
    ] {
        let (doc, parent, child) = wrapped_lineless_fixture(wrapper_css);
        assert!(
            doc.nodes[parent].layout.size.height >= 120.0,
            "wrapper {wrapper_css:?} should keep its full block size"
        );
        assert!(
            fragment_rects(&doc, child).len() <= 1,
            "wrapper {wrapper_css:?} should stay monolithic"
        );
    }
}

#[test]
fn auto_height_columns_balance_wrappers_with_padding_taller_than_a_column() {
    let (doc, parent, child) = wrapped_lineless_fixture("padding-top:100px");

    assert_eq!(doc.nodes[parent].layout.size.height, 55.0);
    assert_eq!(
        fragment_rects(&doc, child)
            .iter()
            .map(|fragment| fragment.3)
            .sum::<f32>(),
        120.0
    );
}

#[test]
fn auto_height_columns_balance_lineless_blocks_inside_nested_wrappers() {
    let (mut doc, parent, child) = nested_wrapped_lineless_fixture();
    assert_eq!(doc.nodes[parent].layout.size.height, 100.0);
    assert!(
        with_bridged_session(&mut doc, |session| lineless::supported_with_wrappers(
            session, parent
        ))
        .is_some(),
        "a span below flow-root is regular column content"
    );
    let fragments = fragment_rects(&doc, child);
    assert_eq!(
        fragments
            .iter()
            .map(|fragment| fragment.0)
            .collect::<Vec<_>>(),
        vec![0, 1, 2, 3],
        "nested wrappers should not make the child monolithic: {fragments:?}"
    );
    assert_eq!(
        fragments.iter().map(|fragment| fragment.3).sum::<f32>(),
        400.0
    );
}

#[test]
fn auto_balance_preserves_spanners_in_the_multicol_formatting_context() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;columns:4;column-gap:0"),
    );
    let wrapper = doc.append_element(Some(parent), "div", Some("display:block"));
    let spanner = doc.append_element(Some(wrapper), "div", Some("display:block;column-span:all"));
    doc.append_element(
        Some(spanner),
        "div",
        Some("display:block;width:25px;height:400px"),
    );
    layout_nested_flex_float_fixture(&mut doc);

    assert!(
        with_bridged_session(&mut doc, |session| lineless::supported_with_wrappers(
            session, parent
        ))
        .is_none(),
        "a spanner in the multicol formatting context must keep the spanning path active"
    );
}

#[test]
fn wrappers_keep_empty_spanners_out_of_the_stream() {
    let spanners = |wrapper_css: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;columns:3"),
        );
        let wrapper = doc.append_element(Some(parent), "div", Some(wrapper_css));
        for css in [
            "display:block;column-span:all;height:10px;margin-bottom:50px",
            "display:block;column-span:all;height:10px;margin-top:80px",
        ] {
            doc.append_element(Some(wrapper), "div", Some(css));
        }
        layout_nested_flex_float_fixture(&mut doc);
        (doc, parent)
    };

    // The margins of the two spanners collapse into the larger one. The
    // plain wrapper makes no box, so the spanners are among the children
    // that the container places.
    let (mut doc, parent) = spanners("display:block");
    assert!(
        doc.children_through_contents(parent)
            .into_iter()
            .all(
                |child| with_bridged_session(&mut doc, |session| spanning::is_spanner(
                    session, child
                ))
            )
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 100.0);

    // Below a flow root they are ordinary blocks of the columns.
    let (mut doc, parent) = spanners("display:flow-root");
    assert!(
        with_bridged_session(&mut doc, |session| lineless::supported_with_wrappers(
            session, parent
        ))
        .is_some()
    );
}

#[test]
fn auto_balance_applies_wrapper_edge_trimming_only_to_boundary_leaves() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;columns:2;column-gap:0"),
    );
    let outer = doc.append_element(Some(parent), "div", Some("display:block;padding-top:2px"));
    let inner = doc.append_element(Some(outer), "div", Some("display:flow-root"));
    let children: Vec<_> = (0..2)
        .map(|_| {
            doc.append_element(
                Some(inner),
                "div",
                Some("display:block;width:25px;height:20px"),
            )
        })
        .collect();
    layout_nested_flex_float_fixture(&mut doc);

    for child in children {
        assert_eq!(
            fragment_rects(&doc, child)
                .iter()
                .map(|fragment| fragment.3)
                .sum::<f32>(),
            20.0,
            "wrapper padding must not trim a non-boundary leaf"
        );
    }
}

#[test]
fn containers_with_content_or_replaced_children_keep_other_strategies() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;columns:2"),
    );
    let child = doc.append_element(Some(parent), "div", Some("display:block;height:100px"));
    layout_nested_flex_float_fixture(&mut doc);
    assert!(
        with_bridged_session(&mut doc, |session| lineless::supported(
            session, parent, true
        ))
        .is_some()
    );
    doc.append_text(child, "text");
    assert!(
        with_bridged_session(&mut doc, |session| lineless::supported(
            session, parent, true
        ))
        .is_none()
    );

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;columns:2"),
    );
    doc.append_element(Some(parent), "input", Some("display:block;height:100px"));
    layout_nested_flex_float_fixture(&mut doc);
    assert!(
        with_bridged_session(&mut doc, |session| lineless::supported(
            session, parent, true
        ))
        .is_none()
    );
}

#[test]
fn only_a_relative_leaf_block_keeps_its_insets_in_the_stream() {
    let supported = |child: &str| {
        let (mut doc, parent, _) = lineless_fixture(
            "display:block;width:100px;height:100px;columns:2;column-gap:0;column-fill:auto",
            &[child],
        );
        with_bridged_session(&mut doc, |session| {
            lineless::supported(session, parent, true)
        })
        .is_some()
    };
    assert!(supported(
        "display:block;height:50px;position:relative;left:5px"
    ));
    assert!(supported(
        "display:block;height:50px;position:relative;left:5px;right:-5px"
    ));
    // The painter adds the offset of a relative box only.
    assert!(!supported(
        "display:block;height:50px;position:sticky;left:5px"
    ));
    // The painter adds a block-axis offset as well, and pagination is told so.
    assert!(supported(
        "display:block;height:50px;position:relative;top:5px"
    ));
    assert!(supported(
        "display:block;height:50px;position:relative;bottom:5px"
    ));
    assert!(!supported(
        "display:block;height:50px;position:static;top:5px"
    ));
}

#[test]
fn a_relative_containing_block_with_insets_keeps_other_strategies() {
    let supported = |block: &str| {
        let (mut doc, parent, _) = absolute_fixture(
            DEFINITE_COLUMNS,
            &[(block, &["position:absolute;top:0;width:10px;height:20px"])],
        );
        with_bridged_session(&mut doc, |session| {
            lineless::supported(session, parent, true)
        })
        .is_some()
    };
    assert!(supported("display:block;position:relative;height:50px"));
    assert!(!supported(
        "display:block;position:relative;left:5px;height:50px"
    ));
}

#[test]
fn an_orthogonal_block_without_lines_is_not_sliced() {
    let (doc, _, children) = lineless_fixture(
        "display:block;width:100px;height:100px;columns:4;column-gap:0;column-fill:auto",
        &["display:block;height:400px;writing-mode:vertical-rl"],
    );
    assert!(fragment_rects(&doc, children[0]).len() <= 1);
}

#[test]
fn a_block_with_size_containment_is_not_sliced() {
    // Size containment makes the box monolithic (CSS Contain 2, 3.1).
    let (mut doc, parent, _) = lineless_fixture(
        "display:block;width:100px;height:100px;columns:4;column-gap:0;column-fill:auto",
        &["display:block;height:400px;contain:size"],
    );
    assert!(
        with_bridged_session(&mut doc, |session| lineless::supported(
            session, parent, true
        ))
        .is_none()
    );
}

#[test]
fn a_nested_multicol_slices_a_block_without_lines_into_its_columns() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:100px;columns:2;column-gap:0;column-fill:auto"),
    );
    let inner = doc.append_element(
        Some(outer),
        "div",
        Some("display:block;height:100px;columns:2;column-gap:0;column-fill:auto"),
    );
    let child = doc.append_element(Some(inner), "div", Some("display:block;height:200px"));
    layout_nested_flex_float_fixture(&mut doc);
    let pieces = fragment_rects(&doc, child);
    assert_eq!(
        pieces
            .iter()
            .map(|&(_, x, y, height)| (x, y, height))
            .collect::<Vec<_>>(),
        vec![(0.0, 0.0, 100.0), (50.0, 0.0, 100.0)]
    );
}

#[test]
fn a_nested_multicol_taller_than_the_outer_column_continues_in_the_next_one() {
    // 500px of nested columns cut at the end of a 300px outer column end
    // with a 200px row in the outer overflow column, whose own overflow
    // column takes the rest of the box (CSS Multi-column 1, 8.2).
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:300px;column-count:1"),
    );
    let inner = doc.append_element(
        Some(outer),
        "div",
        Some("display:block;height:500px;column-count:1"),
    );
    let child = doc.append_element(Some(inner), "div", Some("display:block;height:600px"));
    layout_nested_flex_float_fixture(&mut doc);
    assert_eq!(
        fragment_rects(&doc, child),
        vec![
            (0, 0.0, 0.0, 300.0),
            (1, 0.0, 0.0, 200.0),
            (2, 216.0, 0.0, 100.0)
        ]
    );
    assert_eq!(doc.nodes.column_results(inner).multicol_rows.len(), 2);
    // Layout numbers the records of the container once it finishes, so the
    // later row's box is not a first fragment.
    let records: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == inner)
        .collect();
    assert_eq!(
        records
            .iter()
            .filter(|fragment| fragment.fragment_index == 0)
            .count(),
        1
    );
    assert!(records.iter().all(|fragment| fragment.fragmentainer == 0
        || fragment.fragment_index > 0 && fragment.fragment_count == records.len()));
}

#[test]
fn a_relative_child_of_a_continued_nested_multicol_is_placed_without_its_block_inset() {
    // The boxes that continue in the rows of the outer overflow columns are
    // placed by the rows, and the painter adds the offset of their insets.
    let continued = |child_css: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let outer = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:200px;height:300px;column-count:1"),
        );
        let inner = doc.append_element(
            Some(outer),
            "div",
            Some("display:block;height:500px;column-count:1"),
        );
        let child = doc.append_element(
            Some(inner),
            "div",
            Some(&format!("display:block;height:600px;{child_css}")),
        );
        layout_nested_flex_float_fixture(&mut doc);
        (doc, child)
    };
    let (plain, plain_child) = continued("");
    let (doc, child) = continued("position:relative;top:5px");
    assert_eq!(
        fragment_rects(&doc, child),
        fragment_rects(&plain, plain_child)
    );
    assert_eq!(doc.nodes[child].layout.location.y, 0.0);
    assert!(doc.nodes[child].needs_relative_block_paint_offset());
    assert!(!plain.nodes[plain_child].needs_relative_block_paint_offset());
}

#[test]
fn a_relative_paragraph_of_a_continued_nested_multicol_is_placed_without_its_block_inset() {
    let rows = |paragraph_css: &str| {
        let (mut doc, _, paragraph) =
            styled_nested_paragraph_document(2, 0.0, "", paragraph_css, 25);
        layout_nested_flex_float_fixture(&mut doc);
        (doc, paragraph)
    };
    let (plain, plain_paragraph) = rows("");
    let (doc, paragraph) = rows("position:relative;top:5px");
    let ranges = |doc: &Document, paragraph: usize| {
        doc.nodes[paragraph]
            .ifc_multicol_fragments()
            .map(|ranges| {
                ranges
                    .iter()
                    .map(|range| (range.line_start, range.line_end, range.fragmentainer))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    assert_eq!(ranges(&doc, paragraph).len(), 3);
    assert_eq!(ranges(&doc, paragraph), ranges(&plain, plain_paragraph));
    assert_eq!(
        doc.nodes[paragraph].layout.location.y,
        plain.nodes[plain_paragraph].layout.location.y
    );
    assert!(doc.nodes[paragraph].needs_relative_block_paint_offset());
    assert!(!plain.nodes[plain_paragraph].needs_relative_block_paint_offset());
}

/// A 300px outer column holding a nested column container with `inner_css`,
/// whose 500px of content is cut at the end of the outer column. Returns the
/// container, its child, and the border-box heights of the container's boxes
/// in the outer columns, from the first.
fn continued_nested_multicol(inner_css: &str) -> (Document, usize, usize, Vec<f32>) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:300px;column-count:1"),
    );
    let inner = doc.append_element(
        Some(outer),
        "div",
        Some(&format!(
            "display:block;height:500px;column-count:1;padding:10px 0;{inner_css}"
        )),
    );
    let child = doc.append_element(Some(inner), "div", Some("display:block;height:500px"));
    layout_nested_flex_float_fixture(&mut doc);
    // The container's own record numbers its first box 0 of 3 and holds the
    // outer column's share, so the later records are the boxes of the rows.
    let heights = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == inner && fragment.fragment_index > 0)
        .map(|fragment| fragment.rect.height)
        .collect();
    (doc, inner, child, heights)
}

#[test]
fn a_cloned_nested_multicol_keeps_its_padding_in_every_outer_column() {
    // A box that slices holds content up to the end of each outer column and
    // has no padding in the rows after the first.
    let (doc, _, child, boxes) = continued_nested_multicol("");
    assert_eq!(
        fragment_rects(&doc, child),
        vec![(0, 0.0, 10.0, 290.0), (1, 0.0, 0.0, 210.0)]
    );
    assert_eq!(boxes, vec![300.0, 220.0]);

    // A box that clones has the padding in both rows, so each holds 20px
    // less content and the content starts below the padding.
    let (doc, _, child, boxes) = continued_nested_multicol("box-decoration-break:clone");
    assert_eq!(
        fragment_rects(&doc, child),
        vec![(0, 0.0, 10.0, 280.0), (1, 0.0, 10.0, 220.0)]
    );
    assert_eq!(boxes, vec![300.0, 240.0]);
}

#[test]
fn a_cloned_nested_multicol_fills_its_rows_with_paragraph_lines_between_its_padding() {
    // Twenty 10px lines in a container with 10px of padding on each side
    // fill 80px of a 100px outer column, so the rows hold 8, 8 and 4 lines.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:300px;height:100px;columns:3;column-gap:0;column-fill:auto"),
    );
    let inner = doc.append_element(
        Some(outer),
        "div",
        Some(
            "display:block;columns:1;padding:10px 0;box-decoration-break:clone;\
             font-size:10px;line-height:10px",
        ),
    );
    let paragraph = doc.append_element(Some(inner), "div", Some("display:block"));
    for _ in 0..20 {
        doc.append_text(paragraph, "a");
        doc.append_element(Some(paragraph), "br", None::<&str>);
    }
    layout_nested_flex_float_fixture(&mut doc);
    let ranges: Vec<_> = doc.nodes[paragraph]
        .ifc_multicol_fragments()
        .expect("column ranges")
        .iter()
        .map(|range| (range.line_start, range.line_end, range.fragmentainer))
        .collect();
    assert_eq!(ranges, [(0, 8, 0), (8, 16, 1), (16, 20, 2)]);
    let heights: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == inner && fragment.fragment_index > 0)
        .map(|fragment| fragment.rect.height)
        .collect();
    assert_eq!(heights, [100.0, 100.0, 60.0]);
    assert_eq!(doc.nodes.column_results(inner).multicol_rows.len(), 3);
}

/// A column container of `columns` columns, 100px high and filled in order,
/// holding a one-column container of `lines` 10px lines styled by
/// `inner_css`, not yet laid out. Returns the document, the inner container
/// and its paragraph.
fn nested_paragraph_document(
    columns: usize,
    inner_css: &str,
    lines: usize,
) -> (Document, usize, usize) {
    styled_nested_paragraph_document(columns, 0.0, inner_css, "", lines)
}

/// `nested_paragraph_document` with `paragraph_css` on the paragraph, after a
/// block of `lead` px when that is not zero.
fn styled_nested_paragraph_document(
    columns: usize,
    lead: f32,
    inner_css: &str,
    paragraph_css: &str,
    lines: usize,
) -> (Document, usize, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let outer = doc.append_element(
        Some(body),
        "div",
        Some(&format!(
            "display:block;width:{}px;height:100px;columns:{columns};column-gap:0;\
             column-fill:auto",
            columns * 100
        )),
    );
    if lead > 0.0 {
        doc.append_element(
            Some(outer),
            "div",
            Some(&format!("display:block;height:{lead}px")),
        );
    }
    let inner = doc.append_element(
        Some(outer),
        "div",
        Some(&format!(
            "display:block;columns:1;font-size:10px;line-height:10px;{inner_css}"
        )),
    );
    let paragraph = doc.append_element(
        Some(inner),
        "div",
        Some(&format!("display:block;{paragraph_css}")),
    );
    for _ in 0..lines {
        doc.append_text(paragraph, "a");
        doc.append_element(Some(paragraph), "br", None::<&str>);
    }
    (doc, inner, paragraph)
}

/// `nested_paragraph_document` laid out. Returns the document, the inner
/// container and the paragraph's column ranges as (line start, line end,
/// fragmentainer).
fn nested_paragraph_rows(
    columns: usize,
    inner_css: &str,
    lines: usize,
) -> (Document, usize, Vec<(usize, usize, usize)>) {
    let (mut doc, inner, paragraph) = nested_paragraph_document(columns, inner_css, lines);
    layout_nested_flex_float_fixture(&mut doc);
    let ranges = doc.nodes[paragraph]
        .ifc_multicol_fragments()
        .map(|ranges| {
            ranges
                .iter()
                .map(|range| (range.line_start, range.line_end, range.fragmentainer))
                .collect()
        })
        .unwrap_or_default();
    (doc, inner, ranges)
}

#[test]
fn the_paragraph_rows_of_a_nested_multicol_continue_in_outer_overflow_columns() {
    // Three rows of a 100px column fit the content, but the outer container
    // declares two columns, so the third row is in an overflow column.
    let (doc, inner, ranges) = nested_paragraph_rows(2, "", 25);
    assert_eq!(ranges, [(0, 10, 0), (10, 20, 1), (20, 25, 2)]);
    let heights: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == inner && fragment.fragment_index > 0)
        .map(|fragment| fragment.rect.height)
        .collect();
    assert_eq!(heights, [100.0, 100.0, 50.0]);
    assert_eq!(doc.nodes.column_results(inner).multicol_rows.len(), 3);

    // A box that clones its padding has less room in each row, which can
    // need one more outer column than the lines alone.
    let (doc, inner, ranges) =
        nested_paragraph_rows(2, "padding:10px 0;box-decoration-break:clone", 20);
    assert_eq!(ranges, [(0, 8, 0), (8, 16, 1), (16, 20, 2)]);
    assert_eq!(doc.nodes.column_results(inner).multicol_rows.len(), 3);
}

#[test]
fn the_last_paragraph_row_of_a_nested_multicol_holds_the_margin_below_its_paragraph() {
    // The last row's five lines make 50px, and the 10px margin below the
    // paragraph is part of what the row's columns divide, which is one column
    // here, so the row is 60px high.
    let (mut doc, inner, _) =
        styled_nested_paragraph_document(2, 0.0, "", "margin-bottom:10px", 25);
    layout_nested_flex_float_fixture(&mut doc);
    let heights: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == inner && fragment.fragment_index > 0)
        .map(|fragment| fragment.rect.height)
        .collect();
    assert_eq!(heights, [100.0, 100.0, 60.0]);
}

/// Lay out `styled_nested_paragraph_document` after a block of `lead` px under a
/// fragment budget of `limit`.
fn nested_paragraph_with_limit(
    columns: usize,
    lead: f32,
    inner_css: &str,
    lines: usize,
    limit: usize,
) -> (Document, usize, Result<(), raikiri_traits::LayoutError>) {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let (mut doc, inner, _) = styled_nested_paragraph_document(columns, lead, inner_css, "", lines);
    doc.fragment_tree.limit = limit;
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    let result = layout_single_page(&mut doc, &cascade, page).map(|_| ());
    (doc, inner, result)
}

#[test]
fn paragraph_rows_the_fragment_budget_cannot_hold_report_exhaustion() {
    use raikiri_traits::LayoutError;

    // Whatever the budget, the layout either holds the three rows or reports
    // that it ran out; it never drops the rows and lays the lines out in one
    // column.
    let mut exhausted = false;
    for limit in 1..40 {
        let (doc, inner, result) = nested_paragraph_with_limit(3, 0.0, "", 25, limit);
        match result {
            Ok(()) => assert_eq!(
                doc.nodes.column_results(inner).multicol_rows.len(),
                3,
                "limit {limit} dropped the rows"
            ),
            Err(LayoutError::FragmentLimitExceeded { .. }) => exhausted = true,
            Err(other) => panic!("limit {limit}: {other:?}"),
        }
    }
    assert!(exhausted);
}

#[test]
fn a_nested_multicol_without_room_or_lines_for_paragraph_rows_does_not_continue() {
    // Padding that a clone repeats in every row leaves them no room for
    // content in a 100px column.
    let (doc, inner, ranges) =
        nested_paragraph_rows(2, "padding:60px 0;box-decoration-break:clone", 25);
    assert!(doc.nodes.column_results(inner).multicol_rows.is_empty());
    assert!(
        ranges
            .iter()
            .all(|&(_, _, fragmentainer)| fragmentainer == 0)
    );

    // A container that is taller than the column only for the margin of an
    // empty block has no paragraph to fill rows with.
    let (mut doc, inner, _) = styled_nested_paragraph_document(2, 0.0, "", "margin-top:150px", 0);
    layout_nested_flex_float_fixture(&mut doc);
    assert!(doc.nodes.column_results(inner).multicol_rows.is_empty());
}

#[test]
fn a_nested_multicol_that_cannot_afford_its_rows_here_may_start_in_the_next_column() {
    // The container follows a 60px block, so its rows from here (4 + 10 + 10 +
    // 1 lines) need more records than a budget can have left, while from the
    // top of the next column (10 + 10 + 5 lines) they need fewer. Running out
    // while planning from here does not end the layout if that plan works.
    let rows: Vec<Option<usize>> = (1..40)
        .map(|limit| {
            let (doc, inner, result) = nested_paragraph_with_limit(3, 60.0, "", 25, limit);
            result
                .ok()
                .map(|()| doc.nodes.column_results(inner).multicol_rows.len())
        })
        .collect();
    assert!(rows.contains(&None), "some budget is too small");
    assert!(
        rows.contains(&Some(3)),
        "a tight budget moves the container"
    );
    assert_eq!(rows.last(), Some(&Some(4)), "a large one keeps it here");
}

#[test]
fn a_nested_multicol_that_fits_the_next_column_whole_moves_there_when_its_rows_do_not_fit() {
    // Eight lines after a 60px block continue in a second row from here, but
    // fit a column whole. A budget too small for the two rows moves the
    // container instead of failing, and a larger one never fails after a
    // smaller one succeeded.
    let rows: Vec<Option<usize>> = (1..16)
        .map(|limit| {
            let (doc, inner, result) = nested_paragraph_with_limit(3, 60.0, "", 8, limit);
            result
                .ok()
                .map(|()| doc.nodes.column_results(inner).multicol_rows.len())
        })
        .collect();
    let first_ok = rows
        .iter()
        .position(Option::is_some)
        .expect("some budget works");
    assert!(rows[first_ok..].iter().all(Option::is_some), "{rows:?}");
    assert_eq!(rows[first_ok], Some(0), "the container moves whole");
    assert_eq!(rows.last(), Some(&Some(2)), "a large budget keeps the rows");
}

#[test]
fn paragraph_rows_planning_stops_at_the_fragment_budget() {
    use raikiri_traits::LayoutError;

    // Content that needs far more rows than the budget has records for is
    // reported as exhausted without the rows being made.
    let (doc, inner, result) = nested_paragraph_with_limit(2, 0.0, "", 3000, 20);
    assert!(matches!(
        result,
        Err(LayoutError::FragmentLimitExceeded { .. })
    ));
    assert!(doc.nodes.column_results(inner).multicol_rows.is_empty());

    // So are the fragments of a single row: ten inner columns cut the lines of
    // the first row into ten fragments, more than the budget has records for
    // after the container's own layout.
    let (doc, inner, result) =
        nested_paragraph_with_limit(2, 0.0, "columns:10;column-gap:0", 3000, 30);
    assert!(matches!(
        result,
        Err(LayoutError::FragmentLimitExceeded { .. })
    ));
    assert!(doc.nodes.column_results(inner).multicol_rows.is_empty());
}

#[test]
fn the_rows_of_a_cloned_nested_multicol_start_their_column_rules_below_the_padding() {
    let (doc, inner, ..) = continued_nested_multicol("box-decoration-break:clone");
    let rows = &doc.nodes.column_results(inner).multicol_rows;
    assert_eq!(
        rows.iter()
            .map(|row| (row.context.origin_y, row.height))
            .collect::<Vec<_>>(),
        vec![(10.0, 280.0), (10.0, 220.0)]
    );
    // Every row's box is a whole box, so none is a slice of one.
    assert!(rows.iter().all(|row| row.slice.is_none()));

    let (doc, inner, ..) = continued_nested_multicol("");
    let slices: Vec<_> = doc
        .nodes
        .column_results(inner)
        .multicol_rows
        .iter()
        .map(|row| row.slice)
        .collect();
    assert_eq!(slices, [Some((0.0, 300.0)), Some((300.0, 520.0))]);
}

#[test]
fn a_cloned_nested_multicol_whose_padding_leaves_a_row_no_room_is_not_continued_in_rows() {
    // The padding above and below fills the 300px outer column, so a row has
    // no room for content. A box that slices gives up only its first row's
    // padding, and continues in three.
    let (doc, inner, ..) = continued_nested_multicol("padding:150px 0;box-decoration-break:clone");
    assert!(doc.nodes.column_results(inner).multicol_rows.is_empty());
    let (doc, inner, ..) = continued_nested_multicol("padding:150px 0");
    assert_eq!(doc.nodes.column_results(inner).multicol_rows.len(), 3);
}

#[test]
fn content_past_the_last_column_of_a_definite_height_multicol_overflows_inline() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:100px;column-count:1"),
    );
    doc.append_element(Some(outer), "div", Some("display:block;height:100px"));
    let inner = doc.append_element(
        Some(outer),
        "div",
        Some("display:block;height:50px;column-count:1"),
    );
    doc.append_element(Some(inner), "div", Some("display:block;height:50px"));
    layout_nested_flex_float_fixture(&mut doc);
    assert_eq!(doc.nodes[inner].layout.location, Point { x: 216.0, y: 0.0 });
}

#[test]
fn a_nested_multicol_moves_to_the_next_outer_column_rather_than_cutting_a_box() {
    // The break before the nested container is preferred to cutting its box
    // at the end of the first outer column (CSS Fragmentation 3, 4.4).
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:100px;columns:2;column-gap:0;column-fill:auto"),
    );
    doc.append_element(Some(outer), "div", Some("display:block;height:60px"));
    let inner = doc.append_element(
        Some(outer),
        "div",
        Some("display:block;columns:2;column-gap:0"),
    );
    doc.append_element(Some(inner), "div", Some("display:block;height:100px"));
    layout_nested_flex_float_fixture(&mut doc);
    assert_eq!(doc.nodes[inner].layout.location, Point { x: 100.0, y: 0.0 });
    assert!(doc.nodes.column_results(inner).multicol_rows.is_empty());

    // A break avoided before the container leaves cutting the box instead.
    doc.set_element_inline_style(
        doc.nodes[outer].children[0],
        Some("display:block;height:60px;break-after:avoid".into()),
    );
    layout_nested_flex_float_fixture(&mut doc);
    assert_eq!(doc.nodes[inner].layout.location.x, 0.0);
    assert_eq!(doc.nodes.column_results(inner).multicol_rows.len(), 2);
}

#[test]
fn the_trailing_margin_of_blocks_without_lines_stays_in_the_container() {
    let (doc, parent, _) = lineless_fixture(
        "display:block;width:100px;columns:1",
        &["display:block;height:40px;margin-bottom:20px"],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 60.0);
}

#[test]
fn blocks_with_block_edge_decorations_slice_them_as_the_whole_box_moved_up() {
    for decoration in ["border-top:2px solid", "padding-bottom:2px"] {
        let (doc, _, children) = lineless_fixture(
            "display:block;width:100px;height:100px;columns:2;column-gap:0;column-fill:auto",
            &[&format!("display:block;height:150px;{decoration}")],
        );
        // Each piece is the whole box, moved up by what the pieces before it
        // took, so the column clip shows only the part that belongs to it.
        assert_eq!(
            fragment_rects(&doc, children[0]),
            vec![(0, 0.0, 0.0, 152.0), (1, 50.0, -100.0, 152.0)],
            "{decoration}"
        );
    }
    // A decoration that repeats at each break, or an effect sized from the
    // whole box, cannot be sliced, so the box stays whole.
    for decoration in [
        "border-top:2px solid;box-decoration-break:clone",
        "border-top:2px solid;border-radius:2px",
    ] {
        let (doc, _, children) = lineless_fixture(
            "display:block;width:100px;height:100px;columns:2;column-gap:0;column-fill:auto",
            &[&format!("display:block;height:200px;{decoration}")],
        );
        assert!(fragment_rects(&doc, children[0]).len() <= 1, "{decoration}");
    }
    let (doc, _, children) = lineless_fixture(
        "display:block;width:100px;height:100px;columns:2;column-gap:0;column-fill:auto",
        &["display:block;height:200px;border-left:2px solid"],
    );
    assert_eq!(fragment_rects(&doc, children[0]).len(), 2);
}

#[test]
fn block_end_padding_taller_than_a_column_does_not_stall_the_columns() {
    let (doc, _, children) = lineless_fixture(
        "display:block;width:300px;height:100px;columns:3;column-gap:0;column-fill:auto",
        &["display:block;height:1px;padding-bottom:101px"],
    );
    assert_eq!(
        fragment_rects(&doc, children[0]),
        vec![
            (0, 0.0, 0.0, 102.0),
            (1, 100.0, -1.0, 102.0),
            (2, 200.0, -101.0, 102.0)
        ]
    );
}

#[test]
fn the_padding_of_a_block_in_a_wrapper_resolves_against_the_wrapper() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(Some(body), "div", Some(DEFINITE_COLUMNS));
    let wrapper = doc.append_element(Some(parent), "div", Some("display:block;padding:0 20px"));
    let leaf = doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;height:105px;padding-bottom:50%"),
    );
    layout_nested_flex_float_fixture(&mut doc);
    // The 50% is 30px of the wrapper's 60px content box, so the 135px block
    // breaks at the column end 5px above its padding. Resolved against the
    // 100px column it would be 50px, and the break would fall 15px early.
    let rects = fragment_rects(&doc, leaf);
    assert_eq!(
        rects
            .iter()
            .map(|rect| (rect.0, rect.2))
            .collect::<Vec<_>>(),
        vec![(0, 0.0), (1, -100.0)]
    );
}

#[test]
fn the_last_block_of_a_padded_wrapper_moves_with_the_padding_that_would_break_away() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(Some(body), "div", Some(DEFINITE_COLUMNS));
    let wrapper = doc.append_element(
        Some(parent),
        "div",
        Some("display:block;padding-bottom:50px"),
    );
    let first = doc.append_element(Some(wrapper), "div", Some("display:block;height:50px"));
    let last = doc.append_element(Some(wrapper), "div", Some("display:block;height:50px"));
    layout_nested_flex_float_fixture(&mut doc);
    // The second block fills the rest of the first column and the padding
    // does not fit, so the block follows the padding to the second column
    // instead of leaving it alone there.
    // The block's piece sits in the wrapper's second piece, which is moved up
    // by 50px, so it is 50px down that piece: at the top of the column.
    assert_eq!(fragment_rects(&doc, first), vec![(0, 0.0, 0.0, 50.0)]);
    assert_eq!(fragment_rects(&doc, last), vec![(1, 0.0, 50.0, 50.0)]);
    // The wrapper's second piece shows the last 100px of its 150px, the
    // block and the padding, not the 50px of padding that the gap above the
    // block would leave.
    assert_eq!(
        fragment_rects(&doc, wrapper),
        vec![(0, 0.0, 0.0, 150.0), (1, 100.0, -50.0, 150.0)]
    );
}

#[test]
fn the_padding_of_a_wrapper_that_fills_a_column_is_part_of_the_box_it_shows() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(Some(body), "div", Some(DEFINITE_COLUMNS));
    let wrapper = doc.append_element(
        Some(parent),
        "div",
        Some("display:block;padding-bottom:100px;border-bottom:2px solid"),
    );
    let block = doc.append_element(Some(wrapper), "div", Some("display:block;height:50px"));
    layout_nested_flex_float_fixture(&mut doc);
    // The padding runs from the end of the block to the end of the first
    // column and on into the second, so the second piece is moved up by the
    // whole 100px the first one shows, not by the 50px of the block.
    assert_eq!(fragment_rects(&doc, block)[0], (0, 0.0, 0.0, 50.0));
    assert_eq!(
        fragment_rects(&doc, wrapper),
        vec![(0, 0.0, 0.0, 152.0), (1, 100.0, -100.0, 152.0)]
    );
}

#[test]
fn the_margin_a_column_break_cuts_is_still_part_of_the_box_a_wrapper_shows() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(Some(body), "div", Some(DEFINITE_COLUMNS));
    let wrapper = doc.append_element(
        Some(parent),
        "div",
        Some("display:block;padding-bottom:48px;border-bottom:2px solid"),
    );
    doc.append_element(Some(wrapper), "div", Some("display:block;height:40px"));
    let last = doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;height:50px;margin-top:10px"),
    );
    layout_nested_flex_float_fixture(&mut doc);
    // The last block fills the rest of the first column and its padding and
    // border do not fit, so it follows them to the second column, where the
    // 10px margin above it is cut. The wrapper is 150px tall with the margin,
    // so its second piece is moved up by the 40px of the first block and the
    // margin, and the border ends the column. The last block is as far down
    // that piece, which puts it at the top of the column.
    assert_eq!(fragment_rects(&doc, last)[0], (1, 0.0, 50.0, 50.0));
    assert_eq!(
        fragment_rects(&doc, wrapper),
        vec![(0, 0.0, 0.0, 150.0), (1, 100.0, -50.0, 150.0)]
    );

    // Blocks with no block size between the two let their margins collapse
    // with it.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(Some(body), "div", Some(DEFINITE_COLUMNS));
    let wrapper = doc.append_element(
        Some(parent),
        "div",
        Some("display:block;padding-bottom:48px;border-bottom:2px solid"),
    );
    doc.append_element(Some(wrapper), "div", Some("display:block;height:40px"));
    doc.append_element(Some(wrapper), "div", Some("display:block;margin-top:10px"));
    doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;margin-bottom:5px"),
    );
    doc.append_element(Some(wrapper), "div", Some("display:block;height:50px"));
    layout_nested_flex_float_fixture(&mut doc);
    assert_eq!(
        fragment_rects(&doc, wrapper),
        vec![(0, 0.0, 0.0, 150.0), (1, 100.0, -50.0, 150.0)]
    );

    // A block that fits the column exactly leaves the margin to the next
    // block as well.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(Some(body), "div", Some(DEFINITE_COLUMNS));
    let wrapper = doc.append_element(
        Some(parent),
        "div",
        Some("display:block;padding-bottom:10px"),
    );
    doc.append_element(Some(wrapper), "div", Some("display:block;height:100px"));
    let second = doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;height:80px;margin-top:10px"),
    );
    layout_nested_flex_float_fixture(&mut doc);
    // The second block starts the column, 110px down the wrapper's piece.
    assert_eq!(fragment_rects(&doc, second)[0], (1, 0.0, 110.0, 80.0));
    assert_eq!(
        fragment_rects(&doc, wrapper),
        vec![(0, 0.0, 0.0, 200.0), (1, 100.0, -110.0, 200.0)]
    );
}

#[test]
fn an_absolute_box_in_a_sliced_block_stays_in_its_column() {
    let (doc, _, ids) = absolute_fixture(
        DEFINITE_COLUMNS,
        &[(
            "display:block;position:relative;height:150px;border-top:5px solid;border-bottom:5px solid",
            &["position:absolute;top:130px;width:10px;height:10px"],
        )],
    );
    let absolute = ids[0].1[0];
    let fragments = &doc.fragment_tree.fragments;
    let in_column: Vec<_> = fragments
        .iter()
        .filter(|fragment| fragment.node_id == absolute)
        .map(|fragment| {
            // The parent piece is the whole block moved up by the 100px the
            // first piece took; the box and its clip move up with it.
            let parent = &fragments[fragment.parent.unwrap()];
            let clip = fragment.fragmentainer_clip.unwrap();
            (
                fragment.fragmentainer,
                parent.rect.y + fragment.rect.y,
                parent.rect.y + clip.rect.y,
            )
        })
        .collect();
    // 135px down the block is 35px down the second column.
    assert_eq!(in_column, vec![(1, 35.0, 0.0)]);
}

#[test]
fn auto_filled_blocks_without_lines_report_the_fragment_budget() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::{LayoutError, PageBox};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;columns:2;column-fill:auto"),
    );
    for _ in 0..16 {
        doc.append_element(Some(parent), "div", Some("display:block;height:10px"));
    }
    doc.fragment_tree.limit = 8;
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    assert!(matches!(
        layout_single_page(&mut doc, &cascade, PageBox::A4),
        Err(LayoutError::FragmentLimitExceeded { limit: 8 })
    ));
}

#[test]
fn blocks_painting_whole_box_effects_are_not_sliced() {
    for effect in [
        "background-image:linear-gradient(red,blue)",
        "border-radius:4px",
        "box-shadow:0 0 2px black",
        "outline:1px solid",
        "border-image:linear-gradient(red,blue) 1;border-left:2px solid",
        "opacity:0.5",
        "mix-blend-mode:multiply",
    ] {
        let (doc, _, children) = lineless_fixture(
            "display:block;width:100px;height:100px;columns:2;column-gap:0;column-fill:auto",
            &[&format!("display:block;height:200px;{effect}")],
        );
        assert!(fragment_rects(&doc, children[0]).len() <= 1, "{effect}");
    }
    let (doc, _, children) = lineless_fixture(
        "display:block;width:100px;height:100px;columns:2;column-gap:0;column-fill:auto",
        &["display:block;height:200px;background-color:red"],
    );
    assert_eq!(fragment_rects(&doc, children[0]).len(), 2);
    // Boxes that each fit in a column are not cut, so they keep their effects.
    let (doc, _, children) = lineless_fixture(
        "display:block;width:100px;height:100px;columns:2;column-gap:0;column-fill:auto",
        &[
            "display:block;height:100px;box-shadow:0 0 2px black",
            "display:block;height:100px;box-shadow:0 0 2px black",
        ],
    );
    assert_eq!(
        fragment_rects(&doc, children[1]),
        vec![(1, 50.0, 0.0, 100.0)]
    );
}

#[test]
fn a_minimum_height_leaves_balanced_columns_of_blocks_without_lines_as_tall_as_their_content() {
    // The minimum height is the container's own; the content still divides
    // evenly between the columns.
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:200px;columns:2;column-gap:0;min-height:100px",
        &["display:block;height:40px", "display:block;height:40px"],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 100.0);
    assert_eq!(fragment_rects(&doc, children[0]), vec![(0, 0.0, 0.0, 40.0)]);
    assert_eq!(
        fragment_rects(&doc, children[1]),
        vec![(1, 100.0, 0.0, 40.0)]
    );
    // A box taller than the balanced columns is cut like without the minimum.
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:200px;columns:2;column-gap:0;min-height:300px",
        &["display:block;height:200px"],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 300.0);
    assert_eq!(
        fragment_rects(&doc, children[0]),
        vec![(0, 0.0, 0.0, 100.0), (1, 100.0, 0.0, 100.0)]
    );
}

#[test]
fn a_minimum_height_makes_columns_that_fill_in_turn_taller() {
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:200px;columns:2;column-gap:0;column-fill:auto;min-height:100px",
        &["display:block;height:40px", "display:block;height:40px"],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 100.0);
    assert_eq!(fragment_rects(&doc, children[0]), vec![(0, 0.0, 0.0, 40.0)]);
    assert_eq!(
        fragment_rects(&doc, children[1]),
        vec![(0, 0.0, 40.0, 40.0)]
    );
}

#[test]
fn a_maximum_height_below_the_minimum_does_not_cap_the_balanced_columns() {
    // The minimum wins over the maximum (CSS 2, 10.7), so the columns balance
    // under the minimum.
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:200px;columns:2;column-gap:0;min-height:100px;max-height:30px",
        &["display:block;height:40px", "display:block;height:40px"],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 100.0);
    assert_eq!(fragment_rects(&doc, children[0]), vec![(0, 0.0, 0.0, 40.0)]);
    assert_eq!(
        fragment_rects(&doc, children[1]),
        vec![(1, 100.0, 0.0, 40.0)]
    );
}

#[test]
fn a_maximum_height_above_the_minimum_still_caps_the_balanced_columns() {
    // Four 40px blocks balance to 80px; the maximum cuts the columns at 60px
    // and the rest continues in a third column.
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:200px;columns:2;column-gap:0;min-height:50px;max-height:60px",
        &[
            "display:block;height:40px",
            "display:block;height:40px",
            "display:block;height:40px",
            "display:block;height:40px",
        ],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 60.0);
    let rects: Vec<_> = children.iter().map(|&c| fragment_rects(&doc, c)).collect();
    assert_eq!(
        rects,
        vec![
            vec![(0, 0.0, 0.0, 40.0)],
            vec![(0, 0.0, 40.0, 20.0), (1, 100.0, 0.0, 20.0)],
            vec![(1, 100.0, 20.0, 40.0)],
            vec![(2, 200.0, 0.0, 40.0)],
        ]
    );
}

#[test]
fn a_minimum_height_makes_definite_columns_of_blocks_without_lines_taller() {
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:200px;height:100px;min-height:200px;columns:2;column-gap:0;column-fill:auto",
        &["display:block;height:200px"],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 200.0);
    assert_eq!(
        fragment_rects(&doc, children[0]),
        vec![(0, 0.0, 0.0, 200.0)]
    );
}

#[test]
fn an_inherited_vertical_writing_mode_keeps_blocks_without_lines_whole() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("margin:0;writing-mode:vertical-rl"),
    );
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:100px;columns:2;column-gap:0;column-fill:auto"),
    );
    let child = doc.append_element(Some(parent), "div", Some("display:block;height:200px"));
    layout_nested_flex_float_fixture(&mut doc);
    assert!(
        with_bridged_session(&mut doc, |session| lineless::supported(
            session, parent, true
        ))
        .is_none()
    );
    assert!(fragment_rects(&doc, child).len() <= 1);
}

/// The pieces of a 200px box in two columns of a container that is 200px
/// high. `column-fill: auto` fills the first column with the whole box, and
/// the default balances it into one half per column; Chromium gives both.
fn stretched_box_pieces(fill: &str) -> Vec<(usize, f32, f32, f32)> {
    if fill == "column-fill:auto" {
        vec![(0, 0.0, 0.0, 200.0)]
    } else {
        vec![(0, 0.0, 0.0, 100.0), (1, 50.0, 0.0, 100.0)]
    }
}

/// The values of `column-fill` that [`stretched_box_pieces`] answers for.
const COLUMN_FILLS: [&str; 2] = ["column-fill:auto", "column-fill:balance"];

#[test]
fn blocks_without_lines_fill_the_used_height_of_the_container() {
    // A maximum below the authored height limits the columns.
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:100px;height:200px;max-height:100px;columns:2;column-gap:0;column-fill:auto",
        &["display:block;height:150px"],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 100.0);
    assert_eq!(
        fragment_rects(&doc, children[0]),
        vec![(0, 0.0, 0.0, 100.0), (1, 50.0, 0.0, 50.0)]
    );
    // A flex item stretched by its container keeps the stretched height.
    for fill in COLUMN_FILLS {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let flex = doc.append_element(Some(body), "div", Some("display:flex;height:200px"));
        let css = format!("display:block;width:100px;columns:2;column-gap:0;{fill}");
        let parent = doc.append_element(Some(flex), "div", Some(&css));
        let child = doc.append_element(Some(parent), "div", Some("display:block;height:200px"));
        layout_nested_flex_float_fixture(&mut doc);
        assert_eq!(doc.nodes[parent].layout.size.height, 200.0, "{fill}");
        assert_eq!(
            fragment_rects(&doc, child),
            stretched_box_pieces(fill),
            "{fill}"
        );
    }
}

#[test]
fn a_decorated_block_too_long_for_the_budget_falls_back_whole() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:1px;columns:2;column-gap:0;column-fill:auto"),
    );
    let child = doc.append_element(
        Some(parent),
        "div",
        Some("display:block;height:100000px;background-image:linear-gradient(red,blue)"),
    );
    doc.fragment_tree.limit = 64;
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");
    assert!(fragment_rects(&doc, child).len() <= 1);
}

#[test]
fn a_decorated_block_that_stays_whole_does_not_hide_an_exhausted_budget() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::{LayoutError, PageBox};

    const DECORATED: &str = "display:block;height:1px;background-image:linear-gradient(red,blue)";
    for children in [
        [DECORATED, "display:block;height:100000px"],
        // The budget runs out on the decorated block, which is not cut.
        ["display:block;height:63px", DECORATED],
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;height:1px;columns:2;column-gap:0;column-fill:auto"),
        );
        for child in children {
            doc.append_element(Some(parent), "div", Some(child));
        }
        doc.fragment_tree.limit = 64;
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        let mut page = PageBox::new();
        page.width = 800.0;
        page.height = 600.0;
        assert!(
            matches!(
                layout_single_page(&mut doc, &cascade, page),
                Err(LayoutError::FragmentLimitExceeded { limit: 64 })
            ),
            "{children:?}"
        );
    }
}

#[test]
fn a_grid_stretched_multicol_keeps_its_area_height() {
    for fill in COLUMN_FILLS {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let grid = doc.append_element(
            Some(body),
            "div",
            Some("display:grid;grid-template-rows:200px;grid-template-columns:100px"),
        );
        let css = format!("display:block;columns:2;column-gap:0;{fill}");
        let parent = doc.append_element(Some(grid), "div", Some(&css));
        let child = doc.append_element(Some(parent), "div", Some("display:block;height:200px"));
        layout_nested_flex_float_fixture(&mut doc);
        assert_eq!(doc.nodes[parent].layout.size.height, 200.0, "{fill}");
        assert_eq!(
            fragment_rects(&doc, child),
            stretched_box_pieces(fill),
            "{fill}"
        );
    }
}

#[test]
fn an_inset_positioned_multicol_keeps_its_containing_block_height() {
    for fill in COLUMN_FILLS {
        let css = format!(
            "display:block;position:absolute;top:0;bottom:0;width:100px;columns:2;column-gap:0;{fill}"
        );
        let (doc, parent, children) = lineless_fixture(&css, &["display:block;height:200px"]);
        assert_eq!(doc.nodes[parent].layout.size.height, 600.0, "{fill}");
        assert_eq!(
            fragment_rects(&doc, children[0]),
            stretched_box_pieces(fill),
            "{fill}"
        );
    }
}

#[test]
fn a_maximum_height_only_bounds_balanced_columns_of_blocks_without_lines() {
    // A maximum that does not bind leaves the columns balanced.
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:100px;max-height:300px;columns:2;column-gap:0",
        &["display:block;height:200px"],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 100.0);
    assert_eq!(
        fragment_rects(&doc, children[0]),
        vec![(0, 0.0, 0.0, 100.0), (1, 50.0, 0.0, 100.0)]
    );
    // A binding maximum shortens them.
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:100px;max-height:50px;columns:2;column-gap:0",
        &["display:block;height:200px"],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 50.0);
    assert_eq!(fragment_rects(&doc, children[0])[0], (0, 0.0, 0.0, 50.0));
}

#[test]
fn a_column_flex_item_keeps_its_flexed_height() {
    for fill in COLUMN_FILLS {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let flex = doc.append_element(
            Some(body),
            "div",
            Some("display:flex;flex-direction:column;height:200px"),
        );
        let css = format!("display:block;flex:1;width:100px;columns:2;column-gap:0;{fill}");
        let parent = doc.append_element(Some(flex), "div", Some(&css));
        let child = doc.append_element(Some(parent), "div", Some("display:block;height:200px"));
        layout_nested_flex_float_fixture(&mut doc);
        assert_eq!(doc.nodes[parent].layout.size.height, 200.0, "{fill}");
        assert_eq!(
            fragment_rects(&doc, child),
            stretched_box_pieces(fill),
            "{fill}"
        );
    }
}

#[test]
fn a_shrunk_column_flex_item_keeps_its_flexed_height() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column;height:100px"),
    );
    let parent = doc.append_element(
        Some(flex),
        "div",
        Some("display:block;min-height:0;width:100px;columns:2;column-gap:0"),
    );
    let child = doc.append_element(Some(parent), "div", Some("display:block;height:300px"));
    layout_nested_flex_float_fixture(&mut doc);
    assert_eq!(doc.nodes[parent].layout.size.height, 100.0);
    assert_eq!(
        fragment_rects(&doc, child),
        vec![
            (0, 0.0, 0.0, 100.0),
            (1, 50.0, 0.0, 100.0),
            (2, 100.0, 0.0, 100.0)
        ]
    );
}

#[test]
fn a_shrunk_column_flex_item_bounds_its_columns_inside_its_padding() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column;height:100px"),
    );
    // The looser maximum height leaves the flexed height in charge.
    let parent = doc.append_element(
        Some(flex),
        "div",
        Some(
            "display:block;min-height:0;max-height:90px;padding:10px 0;width:100px;\
             columns:2;column-gap:0",
        ),
    );
    let child = doc.append_element(Some(parent), "div", Some("display:block;height:300px"));
    layout_nested_flex_float_fixture(&mut doc);
    assert_eq!(doc.nodes[parent].layout.size.height, 100.0);
    let heights: Vec<f32> = fragment_rects(&doc, child)
        .into_iter()
        .map(|(_, _, _, height)| height)
        .collect();
    assert_eq!(heights, vec![80.0, 80.0, 80.0, 60.0]);
}

#[test]
fn blocks_without_lines_skip_children_that_generate_no_box() {
    let lineless_children = |children: &[&str], text: Option<&str>| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;columns:2;column-gap:0"),
        );
        doc.append_comment(Some(parent), "skipped");
        if let Some(text) = text {
            doc.append_text(parent, text);
        }
        let ids: Vec<usize> = children
            .iter()
            .map(|style| doc.append_element(Some(parent), "div", Some(*style)))
            .collect();
        layout_nested_flex_float_fixture(&mut doc);
        (
            with_bridged_session(&mut doc, |session| {
                super::lineless::supported(session, parent, true)
            }),
            ids,
        )
    };
    // A box with no display and a comment are skipped, and a minimum height
    // makes the other block one without lines.
    let (found, ids) = lineless_children(&["display:none", "display:block;min-height:10px"], None);
    assert_eq!(found, Some(vec![ids[1]]));
    // An absolutely positioned child leaves the columns: the stream holds
    // the other block alone.
    let (found, ids) = lineless_children(
        &[
            "display:block;height:10px",
            "display:block;position:absolute;height:10px",
        ],
        None,
    );
    assert_eq!(found, Some(vec![ids[0]]));
    // Text that renders keeps the other strategies.
    let (found, _) = lineless_children(&["display:block;height:10px"], Some("text"));
    assert_eq!(found, None);
}

#[test]
fn a_zero_height_multicol_keeps_its_blocks_without_lines_unsliced() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:0;columns:2;column-gap:0"),
    );
    let child = doc.append_element(Some(parent), "div", Some("display:block;height:10px"));
    layout_nested_flex_float_fixture(&mut doc);
    assert_eq!(doc.nodes[parent].layout.size.height, 0.0);
    assert!(fragment_rects(&doc, child).len() <= 1);
}

#[test]
fn compute_multicol_layout_keeps_foundational_child_layouts_when_slicing_fails() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;column-gap:20px;width:200px;height:60px"),
    );
    doc.append_element(
        Some(container),
        "div",
        Some("display:block;min-block-size:40px;break-inside:avoid"),
    );
    // A rounded box taller than a column would be cut, and painting cannot
    // slice its corners, so the children are not sliced, and keep the layout
    // of the unfragmented flow.
    doc.append_element(
        Some(container),
        "div",
        Some("display:block;height:70px;border:2px solid;border-radius:2px"),
    );
    let half = doc.append_element(
        Some(container),
        "div",
        Some("display:block;width:50%;height:10px"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 300.0;
    page.height = 200.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    assert!(doc.layout_fragments().is_empty());
    assert_eq!(doc.nodes[half].layout.size.width, 100.0);
}

#[test]
fn ancestor_width_table_preserves_contents_percentage_and_min_content() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    crate::layout::test_support::with_ahem(&mut doc);
    let body = doc.append_element(Some(0), "body", Some("width:400px"));
    let contents = doc.append_element(Some(body), "div", Some("display:contents;width:80px"));
    let half = doc.append_element(Some(contents), "div", Some("display:block;width:50%"));
    let intrinsic = doc.append_element(Some(half), "div", Some("display:block;width:min-content"));
    let text = doc.append_text(intrinsic, "test");
    let cascade = cascade(&doc, &build_rule_tree(&doc)).expect("cascade");
    crate::layout::bridge::apply_computed_to_style(&mut doc, &cascade).expect("bridge");
    let widths = AncestorFacts::new(&doc, &cascade, 800.0);
    assert_eq!(widths.authored_containing_width(half), Some(400.0));
    assert_eq!(widths.authored_containing_width(text), Some(200.0));
    assert!(!widths.in_intrinsic_width(half));
    assert!(widths.in_intrinsic_width(intrinsic));
    assert!(widths.in_intrinsic_width(text));
    assert_eq!(widths.authored_containing_width(doc.nodes.len()), None);
}

#[test]
fn ancestor_width_table_treats_max_and_fit_content_as_intrinsic() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    crate::layout::test_support::with_ahem(&mut doc);
    let body = doc.append_element(Some(0), "body", Some("width:400px"));
    let max = doc.append_element(Some(body), "div", Some("display:block;width:max-content"));
    let max_text = doc.append_text(max, "test");
    let fit = doc.append_element(Some(body), "div", Some("display:block;width:fit-content"));
    let fit_text = doc.append_text(fit, "test");
    // The limit of the function does not make the width an authored one.
    let limited = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:fit-content(50px)"),
    );
    let limited_text = doc.append_text(limited, "test");
    let cascade = cascade(&doc, &build_rule_tree(&doc)).expect("cascade");
    crate::layout::bridge::apply_computed_to_style(&mut doc, &cascade).expect("bridge");
    let widths = AncestorFacts::new(&doc, &cascade, 800.0);
    for (node, text) in [(max, max_text), (fit, fit_text), (limited, limited_text)] {
        assert!(widths.in_intrinsic_width(node));
        assert!(widths.in_intrinsic_width(text));
        // A keyword width is not an authored containing width: the text
        // looks further up, to the body.
        assert_eq!(widths.authored_containing_width(text), Some(400.0));
    }
}

#[test]
fn ancestor_width_table_marks_the_boxes_layout_sizes_because_they_make_a_context() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    crate::layout::test_support::with_ahem(&mut doc);
    let html = doc.append_element(Some(0), "html", Some("display:block;width:400px"));
    // The overflow of the body goes to the viewport, so the body is no root.
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;margin:0;overflow:hidden"),
    );
    let plain = doc.append_element(Some(body), "div", Some("display:block"));
    let scroller = doc.append_element(Some(plain), "div", Some("display:block;overflow:auto"));
    let below = doc.append_element(Some(scroller), "div", Some("display:block"));
    let text = doc.append_text(below, "test");
    let aligned = doc.append_element(Some(plain), "div", Some("display:block;align-content:end"));
    let columns = doc.append_element(Some(plain), "div", Some("display:block;column-count:2"));
    let contained = doc.append_element(Some(plain), "div", Some("display:block;contain:paint"));
    let visible = doc.append_element(Some(plain), "div", Some("display:block;overflow:clip"));
    let cascade = cascade(&doc, &build_rule_tree(&doc)).expect("cascade");
    crate::layout::bridge::apply_computed_to_style(&mut doc, &cascade).expect("bridge");
    let widths = AncestorFacts::new(&doc, &cascade, 800.0);
    for node in [body, plain, below, visible] {
        assert!(!widths.context_root[node], "{node} is no context root");
    }
    for node in [scroller, aligned, columns, contained] {
        assert!(widths.context_root[node], "{node} is a context root");
        assert!(widths.sized_by_context_root(node));
    }
    // The projected width stays what a paragraph breaks again at, and layout
    // sizes the blocks below a root.
    assert_eq!(widths.authored_containing_width(text), Some(400.0));
    assert!(widths.sized_by_context_root(text));
    assert!(widths.laid_out_container[below]);
    assert!(!widths.sized_by_context_root(plain));
    assert!(!widths.laid_out_container[plain]);
}

#[test]
fn ancestor_width_table_ignores_a_keyword_width_on_a_contents_element() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    crate::layout::test_support::with_ahem(&mut doc);
    let body = doc.append_element(Some(0), "body", Some("width:400px"));
    let mut texts = Vec::new();
    for keyword in ["min-content", "max-content", "fit-content"] {
        let contents = doc.append_element(
            Some(body),
            "div",
            Some(&format!("display:contents;width:{keyword}")),
        );
        texts.push((contents, doc.append_text(contents, "test")));
    }
    let cascade = cascade(&doc, &build_rule_tree(&doc)).expect("cascade");
    crate::layout::bridge::apply_computed_to_style(&mut doc, &cascade).expect("bridge");
    let widths = AncestorFacts::new(&doc, &cascade, 800.0);
    // The element has no box, so nothing below it is inside an intrinsic width.
    for (contents, text) in texts {
        assert!(!widths.in_intrinsic_width(contents));
        assert!(!widths.in_intrinsic_width(text));
    }
}

#[test]
fn ancestor_width_table_ignores_the_width_of_an_inline_box() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    crate::layout::test_support::with_ahem(&mut doc);
    let body = doc.append_element(Some(0), "body", Some("width:400px"));
    // The block around the inline box is the containing block of the block
    // inside it, whatever the `width` of the inline box says (CSS 2.1 10.3.1).
    let outer = doc.append_element(Some(body), "span", Some("display:inline;width:50px"));
    let inner = doc.append_element(Some(outer), "span", Some("display:inline;width:30px"));
    let block = doc.append_element(Some(inner), "div", Some("display:block"));
    let text = doc.append_text(block, "test");
    // So does an inline box with no block in it: no width applies to it.
    let plain = doc.append_element(Some(body), "span", Some("display:inline;width:50px"));
    let plain_text = doc.append_text(plain, "test");
    let cascade = cascade(&doc, &build_rule_tree(&doc)).expect("cascade");
    crate::layout::bridge::apply_computed_to_style(&mut doc, &cascade).expect("bridge");
    let widths = AncestorFacts::new(&doc, &cascade, 800.0);
    assert_eq!(widths.content_width[outer], 400.0);
    assert_eq!(widths.content_width[inner], 400.0);
    assert_eq!(widths.authored_containing_width(block), Some(400.0));
    assert_eq!(widths.authored_containing_width(text), Some(400.0));
    assert_eq!(widths.content_width[plain], 400.0);
    assert_eq!(widths.authored_containing_width(plain_text), Some(400.0));
}

#[test]
fn ancestor_width_table_ignores_a_keyword_width_on_a_non_replaced_inline() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    crate::layout::test_support::with_ahem(&mut doc);
    let body = doc.append_element(Some(0), "body", Some("width:400px"));
    let mut boxes = Vec::new();
    // `width` does not apply to an inline box, but it does once the box is
    // blockified, atomic or floated.
    for (css, applies) in [
        ("display:inline", false),
        ("display:inline;float:left", true),
        ("display:inline-block", true),
        ("display:inline;position:absolute", true),
    ] {
        for keyword in ["min-content", "max-content", "fit-content"] {
            let outer =
                doc.append_element(Some(body), "span", Some(&format!("{css};width:{keyword}")));
            let block = doc.append_element(Some(outer), "div", Some("display:block"));
            let text = doc.append_text(block, "test");
            boxes.push((css, keyword, applies, outer, text));
        }
    }
    let cascade = cascade(&doc, &build_rule_tree(&doc)).expect("cascade");
    crate::layout::bridge::apply_computed_to_style(&mut doc, &cascade).expect("bridge");
    let widths = AncestorFacts::new(&doc, &cascade, 800.0);
    for (css, keyword, applies, outer, text) in boxes {
        assert_eq!(widths.in_intrinsic_width(outer), applies, "{css} {keyword}");
        assert_eq!(widths.in_intrinsic_width(text), applies, "{css} {keyword}");
    }
}

#[test]
fn ancestor_width_table_counts_a_keyword_width_on_a_flex_item() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    crate::layout::test_support::with_ahem(&mut doc);
    let body = doc.append_element(Some(0), "body", Some("display:flex;width:400px"));
    // A flex item is sized by its keyword like any other box, so its text
    // takes the width the keyword gives.
    let item = doc.append_element(Some(body), "div", Some("display:block;width:max-content"));
    let text = doc.append_text(item, "test");
    let cascade = cascade(&doc, &build_rule_tree(&doc)).expect("cascade");
    crate::layout::bridge::apply_computed_to_style(&mut doc, &cascade).expect("bridge");
    let widths = AncestorFacts::new(&doc, &cascade, 800.0);
    assert!(widths.in_intrinsic_width(item));
    assert!(widths.in_intrinsic_width(text));
}

#[test]
fn ancestor_width_table_ignores_a_keyword_width_the_layout_does_not_use() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    crate::layout::test_support::with_ahem(&mut doc);
    let body = doc.append_element(Some(0), "body", Some("display:flex;width:400px"));
    // A replaced element takes its natural size, as if the width were `auto`.
    let image = doc.append_element(Some(body), "img", Some("display:block;width:max-content"));
    let cascade = cascade(&doc, &build_rule_tree(&doc)).expect("cascade");
    crate::layout::bridge::apply_computed_to_style(&mut doc, &cascade).expect("bridge");
    let widths = AncestorFacts::new(&doc, &cascade, 800.0);
    assert!(!widths.in_intrinsic_width(image));
}

#[test]
fn ancestor_width_table_counts_a_keyword_width_on_a_multicol_container() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    crate::layout::test_support::with_ahem(&mut doc);
    let body = doc.append_element(Some(0), "body", Some("display:flex;width:400px"));
    let columns = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;width:max-content"),
    );
    let text = doc.append_text(columns, "test");
    let cascade = cascade(&doc, &build_rule_tree(&doc)).expect("cascade");
    crate::layout::bridge::apply_computed_to_style(&mut doc, &cascade).expect("bridge");
    let widths = AncestorFacts::new(&doc, &cascade, 800.0);
    assert!(widths.in_intrinsic_width(columns));
    assert!(widths.in_intrinsic_width(text));
}

#[test]
fn ancestor_width_table_uses_cascade_resolved_ch_and_percentage_inputs() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let body = doc.append_element(Some(0), "body", None::<&str>);
    let half = doc.append_element(Some(body), "div", Some("display:block;width:50%"));
    let text = doc.append_text(half, "percentage");
    let ch = doc.append_element(Some(body), "div", Some("display:block;width:4ch"));
    let ch_text = doc.append_text(ch, "ch");
    doc.set_font_collection(crate::layout::ifc::test_support::ahem_fonts());
    let cascade = cascade(&doc, &build_rule_tree(&doc)).expect("cascade");
    apply_computed_to_style(&mut doc, &cascade).expect("styles");
    assert_eq!(
        cascade.computed[ch].width,
        ComputedLengthPercentageOrAuto::Px(64.0)
    );
    let resolved_ch = style_dimension_length(
        crate::layout::test_support::bridged_style(&mut doc, &cascade, ch)
            .size
            .width,
    )
    .expect("cascade-resolved ch width should be a finite length");
    assert_eq!(resolved_ch, 64.0);
    for page_width in [800.0, 400.0, 800.0] {
        let rebreak = AncestorFacts::new(&doc, &cascade, page_width);
        assert_eq!(
            rebreak.authored_containing_width(text),
            Some(page_width / 2.0)
        );
        assert_eq!(
            rebreak.authored_containing_width(ch_text),
            Some(resolved_ch)
        );
    }
}

#[test]
fn parent_lookup_matches_arena_edges_through_detached_and_fragment_mutations() {
    fn assert_parents(doc: &Document) {
        let mut from_children = vec![None; doc.nodes.len()];
        for (parent, node) in doc.nodes.iter().enumerate() {
            for &child in &node.children {
                from_children[child] = Some(parent);
            }
        }
        for (child, expected) in from_children.into_iter().enumerate() {
            assert_eq!(doc.parent_of(child), expected);
        }
    }

    let mut doc = Document::new();
    let body = doc.append_element(Some(0), "body", None::<&str>);
    let branch = doc.append_element(Some(body), "div", None::<&str>);
    let child = doc.append_element(Some(branch), "div", None::<&str>);
    let text = doc.append_text(child, "detached text");
    let late_parent = doc.append_element(Some(body), "div", None::<&str>);
    doc.detach_from_parent(branch);
    doc.mark_in_document_flags();
    assert!(!doc.nodes[branch].is_in_document());
    assert_eq!(doc.parent_of(branch), None);
    assert_eq!(doc.parent_of(child), Some(branch));
    assert_eq!(doc.parent_of(text), Some(child));
    assert_parents(&doc);

    doc.attach_child(late_parent, branch);
    assert_parents(&doc);
    let template = doc.append_element(Some(body), "template", None::<&str>);
    let fragment = doc.allocate_template_fragment_root(template);
    let fragment_child = doc.append_element(Some(fragment), "div", None::<&str>);
    doc.append_text(fragment_child, "template text");
    doc.mark_in_document_flags();
    assert_eq!(doc.parent_of(fragment), None);
    assert_eq!(doc.parent_of(fragment_child), Some(fragment));
    assert!(!doc.nodes[fragment_child].is_in_document());
    assert_parents(&doc);

    doc.attach_child(body, fragment);
    assert_eq!(doc.parent_of(fragment), None);
    assert_eq!(doc.parent_of(fragment_child), Some(body));
    assert_parents(&doc);
    doc.reparent_children(branch, late_parent);
    assert_eq!(doc.parent_of(child), Some(late_parent));
    assert_parents(&doc);
    doc.retain_children(|id| id != child);
    assert_eq!(doc.parent_of(child), None);
    assert_eq!(doc.parent_of(text), Some(child));
    assert_parents(&doc);
}

#[test]
fn a_paragraph_continued_in_a_later_column_starts_at_its_top() {
    // Orphans keep the paragraph out of the first column, and widows leave
    // the second one a line short: the third column still starts with the
    // fifth line at its top.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let multicol = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:block;width:300px;columns:3;column-gap:0;column-fill:auto;height:50px;\
             orphans:3;widows:3;font-size:10px;line-height:10px",
        ),
    );
    let first = doc.append_element(Some(multicol), "div", Some("display:block"));
    for _ in 0..3 {
        doc.append_text(first, "a");
        doc.append_element(Some(first), "br", None::<&str>);
    }
    let second = doc.append_element(Some(multicol), "div", Some("display:block"));
    for _ in 0..7 {
        doc.append_text(second, "b");
        doc.append_element(Some(second), "br", None::<&str>);
    }
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade Ok");
    let mut page = raikiri_traits::PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    let ranges: Vec<_> = doc.nodes[second]
        .ifc_multicol_fragments()
        .expect("column ranges")
        .iter()
        .map(|range| (range.line_start, range.line_end, range.fragmentainer))
        .collect();
    assert_eq!(ranges, [(0, 4, 1), (4, 7, 2)]);
    let line_tops = |column| {
        let positioned =
            crate::PositionedLines::new(&doc, &cascade, second, Some(column)).expect("lines");
        positioned
            .all_lines()
            .iter()
            .enumerate()
            .filter_map(|(index, line)| {
                Some(positioned.line_offset(index)?.1 + line.block_offset())
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(line_tops(1), [0.0, 10.0, 20.0, 30.0]);
    assert_eq!(line_tops(2), [0.0, 10.0, 20.0]);
    // Each column holds a fragment of the paragraph at its top; the first
    // one runs to the column's end.
    let fragments: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == second)
        .map(|fragment| {
            (
                fragment.fragmentainer,
                fragment.rect.y,
                fragment.rect.height,
            )
        })
        .collect();
    assert_eq!(fragments, [(1, 0.0, 50.0), (2, 0.0, 30.0)]);
}

#[test]
fn a_nested_column_container_keeps_its_own_fragment_height() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let multicol = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:block;width:300px;columns:3;column-gap:0;column-fill:auto;height:80px;\
             font-size:10px;line-height:10px",
        ),
    );
    let first = doc.append_element(Some(multicol), "div", Some("display:block"));
    for _ in 0..2 {
        doc.append_text(first, "a");
        doc.append_element(Some(first), "br", None::<&str>);
    }
    let nested = doc.append_element(
        Some(multicol),
        "div",
        Some("display:block;columns:2;column-gap:0;height:20px"),
    );
    for _ in 0..4 {
        doc.append_text(nested, "b");
        doc.append_element(Some(nested), "br", None::<&str>);
    }
    layout_nested_flex_float_fixture(&mut doc);

    let heights: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == nested)
        .map(|fragment| fragment.rect.height)
        .collect();
    assert_eq!(heights.first(), Some(&20.0));
}

#[test]
fn a_nested_multicol_whose_last_row_and_bottom_padding_overflow_the_outer_column_is_not_continued_in_rows()
 {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:100px;columns:2;column-gap:0;column-fill:auto"),
    );
    let inner = doc.append_element(
        Some(outer),
        "div",
        Some("display:block;columns:2;column-gap:0;padding-bottom:10px"),
    );
    doc.append_element(Some(inner), "div", Some("display:block;height:400px"));
    layout_nested_flex_float_fixture(&mut doc);
    // The last row fills the outer column, so its bottom padding has no room.
    assert!(doc.nodes.column_results(inner).multicol_rows.is_empty());

    doc.set_element_inline_style(inner, Some("display:block;columns:2;column-gap:0".into()));
    layout_nested_flex_float_fixture(&mut doc);
    assert_eq!(doc.nodes.column_results(inner).multicol_rows.len(), 2);
}

/// A multicol container whose children are each a containing block for the
/// absolutely positioned boxes listed with it.
fn absolute_fixture(
    container_css: &str,
    children: &[(&str, &[&str])],
) -> (Document, usize, Vec<(usize, Vec<usize>)>) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(Some(body), "div", Some(container_css));
    let ids = children
        .iter()
        .map(|(css, boxes)| {
            let child = doc.append_element(Some(parent), "div", Some(*css));
            let boxes = boxes
                .iter()
                .map(|css| doc.append_element(Some(child), "div", Some(*css)))
                .collect();
            (child, boxes)
        })
        .collect();
    layout_nested_flex_float_fixture(&mut doc);
    (doc, parent, ids)
}

fn fragment_clips(doc: &Document, node: usize) -> Vec<crate::fragment::FragmentRect> {
    doc.fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == node)
        .filter_map(|fragment| fragment.fragmentainer_clip)
        .map(|clip| {
            assert!(clip.clip_x && clip.clip_y);
            crate::fragment::FragmentRect {
                x: clip.rect.x,
                y: clip.rect.y,
                width: clip.rect.width,
                height: clip.rect.height,
            }
        })
        .collect()
}

const DEFINITE_COLUMNS: &str =
    "display:block;width:200px;height:100px;columns:2;column-gap:0;column-fill:auto";

#[test]
fn an_absolute_box_breaks_at_the_column_ends_of_its_containing_block() {
    let (doc, _, ids) = absolute_fixture(
        DEFINITE_COLUMNS,
        &[(
            "display:block;position:relative;height:50px",
            &["position:absolute;top:30px;width:10px;height:100px"],
        )],
    );
    let (block, boxes) = &ids[0];
    let block_record = doc
        .fragment_tree
        .fragments
        .iter()
        .position(|fragment| fragment.node_id == *block)
        .unwrap();
    // Each piece is the whole box, moved into its column and clipped to it.
    assert_eq!(
        fragment_rects(&doc, boxes[0]),
        vec![(0, 0.0, 30.0, 100.0), (1, 100.0, -70.0, 100.0)]
    );
    assert!(
        doc.fragment_tree
            .fragments
            .iter()
            .filter(|fragment| fragment.node_id == boxes[0])
            .all(|fragment| fragment.parent == Some(block_record))
    );
    assert_eq!(
        fragment_clips(&doc, boxes[0]),
        vec![
            crate::fragment::FragmentRect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
            crate::fragment::FragmentRect {
                x: 100.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
        ]
    );
}

#[test]
fn an_absolute_box_past_the_last_column_continues_in_overflow_columns() {
    let (doc, _, ids) = absolute_fixture(
        DEFINITE_COLUMNS,
        &[(
            "display:block;position:relative;height:10px",
            &["position:absolute;top:0;width:10px;height:250px"],
        )],
    );
    let columns: Vec<usize> = fragment_rects(&doc, ids[0].1[0])
        .into_iter()
        .map(|(column, ..)| column)
        .collect();
    assert_eq!(columns, vec![0, 1, 2]);
}

#[test]
fn an_absolute_box_breaks_where_its_overflow_below_its_border_ends() {
    let (mut doc, _, ids) = absolute_fixture(
        DEFINITE_COLUMNS,
        &[(
            "display:block;position:relative;height:10px",
            &["position:absolute;top:0;width:10px;height:0;border-top:10px solid"],
        )],
    );
    let absolute = ids[0].1[0];
    // The child sits below the border, so the box reaches 105px down.
    doc.append_element(Some(absolute), "div", Some("display:block;height:95px"));
    layout_nested_flex_float_fixture(&mut doc);
    let columns: Vec<usize> = fragment_rects(&doc, absolute)
        .into_iter()
        .map(|(column, ..)| column)
        .collect();
    assert_eq!(columns, vec![0, 1]);
}

#[test]
fn an_absolute_box_starts_where_its_overflow_above_it_starts() {
    let (mut doc, _, ids) = absolute_fixture(
        DEFINITE_COLUMNS,
        &[(
            "display:block;position:relative;height:150px",
            &["position:absolute;top:110px;width:10px;height:10px"],
        )],
    );
    let absolute = ids[0].1[0];
    // The child is moved up into the first column.
    doc.append_element(
        Some(absolute),
        "div",
        Some("position:relative;top:-30px;height:10px"),
    );
    layout_nested_flex_float_fixture(&mut doc);
    assert_eq!(
        fragment_rects(&doc, absolute),
        vec![(0, 0.0, 110.0, 10.0), (1, 0.0, 10.0, 10.0)]
    );
}

#[test]
fn balanced_columns_grow_to_hold_an_absolute_box() {
    let (doc, _, ids) = absolute_fixture(
        "display:block;width:200px;columns:2;column-gap:0",
        &[(
            "display:block;position:relative;height:100px",
            &["position:absolute;top:0;width:10px;height:300px"],
        )],
    );
    // The box in flow alone balances at 50px; the positioned box makes the
    // columns 150px tall, so that it ends in the last one. The box in flow
    // ends in the first column, whose piece holds the second piece of the
    // positioned box, one column to the right.
    assert_eq!(
        fragment_rects(&doc, ids[0].1[0]),
        vec![(0, 0.0, 0.0, 300.0), (1, 100.0, -150.0, 300.0)]
    );
    assert_eq!(fragment_clips(&doc, ids[0].1[0])[1].height, 150.0);
}

#[test]
fn absolute_boxes_the_columns_cannot_hold_keep_the_other_strategies() {
    let unbroken = |block: &str, absolute: &str| {
        let (doc, _, ids) = absolute_fixture(DEFINITE_COLUMNS, &[(block, &[absolute])]);
        fragment_rects(&doc, ids[0].1[0]).is_empty()
    };
    let block = "display:block;position:relative;height:50px";
    // A box that starts above the columns.
    assert!(unbroken(
        block,
        "position:absolute;top:-10px;width:10px;height:20px"
    ));
    // Pieces that would not fit in the fragment budget.
    assert!(unbroken(
        block,
        "position:absolute;top:0;width:10px;height:10000000px",
    ));
}

#[test]
fn a_cut_containing_block_holds_absolute_pieces_in_the_columns_after_its_own() {
    // The 150px block ends 50px down the second column; the 250px box
    // continues in an overflow column.
    let (doc, _, ids) = absolute_fixture(
        DEFINITE_COLUMNS,
        &[(
            "display:block;position:relative;height:150px",
            &["position:absolute;top:0;width:10px;height:250px"],
        )],
    );
    let (block, absolute) = (ids[0].0, ids[0].1[0]);
    let fragments = |node: usize| {
        doc.fragment_tree
            .fragments
            .iter()
            .enumerate()
            .filter(move |(_, fragment)| fragment.node_id == node)
    };
    let pieces: Vec<_> = fragments(absolute)
        .map(|(_, fragment)| (fragment.fragmentainer, fragment.parent))
        .collect();
    let block_pieces: Vec<_> = fragments(block).map(|(id, _)| Some(id)).collect();
    assert_eq!(
        pieces,
        vec![
            (0, block_pieces[0]),
            (1, block_pieces[1]),
            (2, block_pieces[1])
        ]
    );
    // The block's last piece shows the box in the column after it.
    let clip = doc.fragment_tree.fragments[block_pieces[1].unwrap()]
        .fragmentainer_clip
        .unwrap();
    assert_eq!((clip.rect.x, clip.rect.width), (100.0, 200.0));
}

#[test]
fn only_a_positioned_block_breaks_the_absolute_boxes_it_contains() {
    let supported = |block: &str, absolute: &str, out_of_flow: bool| {
        let (mut doc, parent, _) = absolute_fixture(DEFINITE_COLUMNS, &[(block, &[absolute])]);
        with_bridged_session(&mut doc, |session| {
            lineless::supported(session, parent, out_of_flow)
        })
        .is_some()
    };
    let absolute = "position:absolute;top:0;width:10px;height:20px";
    let block = "display:block;position:relative;height:50px";
    assert!(supported(block, absolute, true));
    assert!(!supported(block, absolute, false));
    // A static block is not their containing block.
    assert!(!supported("display:block;height:50px", absolute, true));
    // A transformed block contains fixed boxes too.
    assert!(!supported(
        "display:block;position:relative;height:50px;transform:scale(2)",
        absolute,
        true,
    ));
    // A fixed box has the viewport as its containing block.
    assert!(!supported(
        block,
        "position:fixed;top:0;width:10px;height:20px",
        true
    ));
}

#[test]
fn a_containing_block_that_holds_blocks_breaks_with_them_and_its_absolute_boxes() {
    let (doc, _, ids) = absolute_fixture(
        DEFINITE_COLUMNS,
        &[
            ("display:block;height:90px", &[]),
            (
                "display:block;position:relative",
                &[
                    "display:block;height:20px",
                    "position:absolute;top:0;width:10px;height:20px",
                ],
            ),
        ],
    );
    let (wrapper, boxes) = &ids[1];
    // The wrapper's pieces span its block's pieces in each column.
    assert_eq!(
        fragment_rects(&doc, *wrapper),
        vec![(0, 0.0, 90.0, 10.0), (1, 100.0, 0.0, 10.0)]
    );
    let wrapper_records: Vec<usize> = doc
        .fragment_tree
        .fragments
        .iter()
        .enumerate()
        .filter(|(_, fragment)| fragment.node_id == *wrapper)
        .map(|(index, _)| index)
        .collect();
    for node in boxes {
        let parents: Vec<Option<usize>> = doc
            .fragment_tree
            .fragments
            .iter()
            .filter(|fragment| fragment.node_id == *node)
            .map(|fragment| fragment.parent)
            .collect();
        assert_eq!(
            parents,
            wrapper_records
                .iter()
                .copied()
                .map(Some)
                .collect::<Vec<_>>()
        );
    }
    assert_eq!(
        fragment_rects(&doc, boxes[0]),
        vec![(0, 0.0, 0.0, 10.0), (1, 0.0, 0.0, 10.0)]
    );
    assert_eq!(
        fragment_rects(&doc, boxes[1]),
        vec![(0, 0.0, 0.0, 20.0), (1, 0.0, -10.0, 20.0)]
    );
}

#[test]
fn only_a_plain_containing_block_holds_blocks_in_the_column_stream() {
    let supported = |block: &str, out_of_flow: bool| {
        let (mut doc, parent, _) = absolute_fixture(
            DEFINITE_COLUMNS,
            &[(
                block,
                &[
                    "display:block;height:20px",
                    "position:absolute;top:0;width:10px;height:20px",
                ],
            )],
        );
        with_bridged_session(&mut doc, |session| {
            lineless::supported(session, parent, out_of_flow)
        })
        .is_some()
    };
    let block = "display:block;position:relative";
    assert!(supported(block, true));
    assert!(!supported(block, false));
    // Blocks in a box that is not their absolute boxes' containing block
    // keep the other strategies.
    assert!(!supported("display:block", true));
    // A wrapper's borders, padding and own block size are not sliced.
    assert!(!supported(
        "display:block;position:relative;border-top:1px solid",
        true
    ));
    assert!(!supported(
        "display:block;position:relative;height:50px",
        true
    ));
    assert!(!supported(
        "display:block;position:relative;max-height:50px",
        true
    ));
    assert!(!supported(
        "display:block;position:relative;min-height:100%",
        true
    ));
    assert!(supported(
        "display:block;position:relative;min-height:0",
        true
    ));
    assert!(!supported(
        "display:block;position:relative;break-inside:avoid",
        true
    ));
    // A block with content of its own has lines or boxes to break between.
    let (mut doc, parent, ids) = absolute_fixture(
        DEFINITE_COLUMNS,
        &[(
            block,
            &[
                "display:block;height:20px",
                "position:absolute;top:0;width:10px;height:20px",
            ],
        )],
    );
    doc.append_element(Some(ids[0].1[0]), "div", Some("height:10px"));
    assert!(
        with_bridged_session(&mut doc, |session| lineless::supported(
            session, parent, true
        ))
        .is_none()
    );
}

#[test]
fn only_a_first_child_at_the_top_of_a_multicol_starts_the_outer_columns() {
    let starts = |outer: &str, before: Option<&str>, nested: &str| {
        let children: Vec<(&str, &[&str])> = before
            .into_iter()
            .chain([nested])
            .map(|css| (css, &[] as &[&str]))
            .collect();
        let (mut doc, _, ids) = absolute_fixture(outer, &children);
        with_bridged_session(&mut doc, |session| {
            lineless::starts_the_outer_columns(session, ids.last().unwrap().0)
        })
    };
    let nested = "display:block;columns:2;height:50px";
    assert!(starts(DEFINITE_COLUMNS, None, nested));
    // Earlier content, a top margin or a top padding moves it down.
    assert!(!starts(
        DEFINITE_COLUMNS,
        Some("display:block;height:40px"),
        nested
    ));
    assert!(!starts(
        DEFINITE_COLUMNS,
        None,
        "display:block;columns:2;height:50px;margin-top:10px"
    ));
    assert!(!starts(
        &format!("{DEFINITE_COLUMNS};padding-top:10px"),
        None,
        nested
    ));
    // So does text before it, which collapsible white space is not.
    let text_before_in = |outer: &str, text: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(Some(body), "div", Some(format!("display:block;{outer}")));
        doc.append_text(parent, text);
        let nested =
            doc.append_element(Some(parent), "div", Some(format!("display:block;{nested}")));
        layout_nested_flex_float_fixture(&mut doc);
        with_bridged_session(&mut doc, |session| {
            lineless::starts_the_outer_columns(session, nested)
        })
    };
    let text_before = |text: &str| text_before_in(DEFINITE_COLUMNS, text);
    assert!(!text_before("text"));
    assert!(text_before("  "));
    // A no-break space and preserved white space make a line.
    assert!(!text_before("\u{a0}"));
    assert!(!text_before_in(
        &format!("{DEFINITE_COLUMNS};white-space:pre"),
        " \n "
    ));
    // A parent that is not a multicol container may itself sit anywhere.
    assert!(!starts("display:block;height:100px", None, nested));
    // The root has no parent.
    let mut doc = Document::new();
    assert!(!with_bridged_session(&mut doc, |session| {
        lineless::starts_the_outer_columns(session, 0)
    }));
}

#[test]
fn only_in_flow_paragraphs_with_content_heights_count_as_paragraph_children() {
    let paragraphs_in = |child_style: &str, media| {
        let mut doc = Document::new();
        doc.set_fragmentation_media(media);
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;height:40px;column-count:2;column-gap:20px"),
        );
        let first = doc.append_element(Some(parent), "p", Some("display:block;margin:0"));
        doc.append_text(first, "A");
        let second = doc.append_element(Some(parent), "p", Some(child_style));
        doc.append_text(second, "B");
        layout_nested_flex_float_fixture(&mut doc);
        with_bridged_session(&mut doc, |session| {
            multicol_has_only_paragraph_children(session, parent, false)
        })
    };
    let paragraphs =
        |child_style: &str| paragraphs_in(child_style, raikiri_style::MediaType::Screen);
    // Printed columns cut a scroll container between its lines, as they cut
    // a box that does not clip; on screen they place it whole.
    assert!(paragraphs_in(
        "display:block;height:20px;overflow:hidden",
        raikiri_style::MediaType::Print
    ));
    assert!(paragraphs("display:block;margin:0"));
    // A single paragraph keeps the existing path.
    assert!(!paragraphs("display:none"));
    assert!(paragraphs(
        "display:block;margin:0 4px;padding-left:2px;border-right:2px solid"
    ));
    // A relative offset is taken out of the column location, so the planner
    // can place the paragraph.
    assert!(paragraphs(
        "display:block;margin:0;position:relative;left:10px;right:-10px"
    ));
    assert!(paragraphs(
        "display:block;margin:0;position:relative;top:5px"
    ));
    // Padding and border above the first line or below the last are sliced
    // between the pieces.
    assert!(paragraphs("display:block;margin:0;padding-top:2px"));
    assert!(paragraphs("display:block;margin:0;border-bottom:2px solid"));
    // The planner collapses the margins of lengths and drops them at a break.
    assert!(paragraphs("display:block;margin-top:20px"));
    assert!(paragraphs("display:block;margin-bottom:20px"));
    // A box that repeats its edges at every break has them in each piece,
    // and one that paints an effect sized from its whole border box paints
    // the whole box cut at the breaks.
    assert!(paragraphs(
        "display:block;margin:0;padding-top:2px;box-decoration-break:clone"
    ));
    assert!(paragraphs(
        "display:block;margin:0;padding-bottom:2px;border-radius:4px"
    ));
    // An effect applied to the box as one image keeps the box whole.
    assert!(!paragraphs(
        "display:block;margin:0;padding-bottom:2px;opacity:0.5"
    ));
    assert!(!paragraphs(
        "display:block;margin:0;padding-bottom:2px;transform:rotate(5deg)"
    ));
    // A box of lines with a height of its own goes whole to a column.
    assert!(paragraphs("display:block;margin:0;height:20px"));
    assert!(paragraphs(
        "display:block;margin:0 0 4px;height:20px;padding:2px"
    ));
    // A box that makes a formatting context of its own goes whole to a
    // column when it holds one row of lines, and a flow-root box of lines
    // breaks between them.
    for style in [
        "display:grid",
        "display:flex",
        "display:table",
        "display:flow-root",
    ] {
        assert!(paragraphs(style), "{style}");
    }
    assert!(!paragraphs("display:grid;float:left"));
    assert!(!paragraphs("display:flex;margin-top:auto"));
    for style in [
        "display:list-item",
        "display:block;position:absolute",
        "display:block;float:left",
        "display:block;height:20px;overflow:hidden",
        "display:block;height:20px;float:right",
        "display:block;height:20px;writing-mode:vertical-rl",
        "display:block;height:20px;break-inside:avoid",
        "display:block;height:20px;margin-top:auto",
        "display:block;height:50%;margin:0",
        "display:block;min-height:20px",
        "display:block;max-height:20px",
        "display:block;margin:0;writing-mode:vertical-rl",
        "display:block;margin:0;position:sticky;left:10px",
        "display:block;margin:0;position:sticky;top:5px",
    ] {
        assert!(!paragraphs(style), "{style}");
    }
}

#[test]
fn an_absolute_box_in_an_empty_containing_block_starts_in_an_overflow_column() {
    let (doc, _, ids) = absolute_fixture(
        "display:block;width:100px;height:100px;columns:2;column-gap:0;column-fill:auto",
        &[(
            "display:block;position:relative",
            &["position:absolute;top:300px;width:50px;height:200px"],
        )],
    );
    assert_eq!(
        fragment_rects(&doc, ids[0].1[0]),
        vec![(3, 150.0, 0.0, 200.0), (4, 200.0, -100.0, 200.0)]
    );
}

#[test]
fn an_absolute_box_in_an_empty_containing_block_starts_in_the_first_column() {
    let (doc, _, ids) = absolute_fixture(
        DEFINITE_COLUMNS,
        &[(
            "display:block;position:relative",
            &["position:absolute;top:0;width:10px;height:250px"],
        )],
    );
    assert_eq!(
        fragment_rects(&doc, ids[0].1[0]),
        vec![
            (0, 0.0, 0.0, 250.0),
            (1, 100.0, -100.0, 250.0),
            (2, 200.0, -200.0, 250.0),
        ]
    );
}

#[test]
fn a_containing_block_with_no_block_size_is_sliced_for_the_absolute_boxes_it_holds() {
    let supported = |block: &str, absolute: Option<&str>, out_of_flow: bool| {
        let boxes: Vec<&str> = absolute.into_iter().collect();
        let (mut doc, parent, _) = absolute_fixture(DEFINITE_COLUMNS, &[(block, &boxes)]);
        with_bridged_session(&mut doc, |session| {
            lineless::supported(session, parent, out_of_flow)
        })
        .is_some()
    };
    let absolute = "position:absolute;top:0;width:10px;height:20px";
    let block = "display:block;position:relative";
    assert!(supported(block, Some(absolute), true));
    assert!(!supported(block, Some(absolute), false));
    // Without an absolute box there is nothing to break.
    assert!(!supported(block, None, true));
    // A static block is not their containing block.
    assert!(!supported("display:block", Some(absolute), true));
    // A fixed box has the viewport as its containing block.
    assert!(!supported(
        block,
        Some("position:fixed;top:0;width:10px;height:20px"),
        true,
    ));
}

#[test]
fn a_relative_column_child_is_placed_without_its_inset() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    // The painter adds the inset of a box that is placed in a column, so
    // the location layout gives it is the column's own.
    for inset in ["left:5px", "right:5px", "left:10%", "left:5px;top:3px"] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", None::<&str>);
        let container = doc.append_element(
            Some(body),
            "div",
            Some("display:block;column-count:2;column-gap:20px;width:100px;height:40px;column-fill:auto"),
        );
        let child = doc.append_element(
            Some(container),
            "div",
            Some(format!("display:block;position:relative;{inset}").as_str()),
        );
        doc.append_text(child, "A B C");

        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");

        let layout = doc.nodes[child].layout;
        assert_eq!(layout.location.x, 0.0, "{inset}");
        assert_eq!(layout.size.width, 40.0, "{inset}");
    }
}

#[test]
fn a_relative_column_child_with_a_block_inset_is_placed_in_its_column() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    for inset in ["top:5px", "bottom:-5px", "left:5px;top:5px", "top:10%"] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", None::<&str>);
        let container = doc.append_element(
            Some(body),
            "div",
            Some("display:block;column-count:2;column-gap:20px;width:100px;height:40px"),
        );
        let style = format!("display:block;height:40px;position:relative;{inset}");
        let children =
            [(); 2].map(|()| doc.append_element(Some(container), "div", Some(style.as_str())));

        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");

        // The columns give the location without the offset, which the painter
        // adds, and pagination is told so.
        for (child, x) in children.into_iter().zip([0.0, 60.0]) {
            let layout = doc.nodes[child].layout;
            assert_eq!(
                (layout.location.x, layout.location.y, layout.size.width),
                (x, 0.0, 40.0),
                "{inset}"
            );
            assert!(
                doc.nodes[child].needs_relative_block_paint_offset(),
                "{inset}"
            );
        }
    }
}

#[test]
fn a_relative_paragraph_with_a_block_inset_is_placed_in_its_column() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;column-gap:20px;width:100px;height:40px"),
    );
    let paragraphs = ["A", "B"].map(|text| {
        let paragraph = doc.append_element(
            Some(container),
            "p",
            Some("display:block;margin:0;position:relative;top:5px"),
        );
        doc.append_text(paragraph, text);
        paragraph
    });
    let plain = doc.append_element(Some(container), "p", Some("display:block;margin:0"));
    doc.append_text(plain, "C");

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");

    // The planner gives the location of the column, without the offset.
    let first = doc.nodes[paragraphs[0]].layout;
    assert_eq!(
        (first.location.x, first.location.y, first.size.width),
        (0.0, 0.0, 40.0)
    );
    for paragraph in paragraphs {
        assert!(doc.nodes[paragraph].needs_relative_block_paint_offset());
    }
    assert!(!doc.nodes[plain].needs_relative_block_paint_offset());
}

#[test]
fn a_relative_column_child_keeps_its_block_inset_when_the_columns_do_not_place_it() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;column-gap:20px;width:100px;height:40px"),
    );
    // A rounded box taller than a column would be cut, and painting cannot
    // slice its corners, so the boxes stay in block flow, where layout moves
    // them by their offset.
    let child = doc.append_element(
        Some(container),
        "div",
        Some("display:block;height:70px;border:2px solid;border-radius:2px;position:relative;top:5px"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");

    assert_eq!(doc.nodes[child].layout.location.y, 5.0);
    assert!(!doc.nodes[child].needs_relative_block_paint_offset());
}

#[test]
fn a_relative_column_child_that_holds_boxes_is_placed_without_its_inset() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    // A wrapper holding a paragraph, and a nested column container, are
    // moved by the painter together with everything inside them, so the
    // location layout gives them is the column's own as well.
    for inner_style in [
        "display:block",
        "display:block;column-count:2;column-gap:10px",
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", None::<&str>);
        let container = doc.append_element(
            Some(body),
            "div",
            Some("display:block;column-count:2;column-gap:20px;width:100px;height:40px;column-fill:auto"),
        );
        let child = doc.append_element(
            Some(container),
            "div",
            Some(format!("{inner_style};position:relative;left:5px").as_str()),
        );
        let paragraph = doc.append_element(Some(child), "p", Some("display:block"));
        doc.append_text(paragraph, "A B C");

        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");

        let layout = doc.nodes[child].layout;
        assert_eq!(layout.location.x, 0.0, "{inner_style}");
        assert_eq!(layout.size.width, 40.0, "{inner_style}");
    }
}

#[test]
fn authored_auto_block_width_accounts_for_box_sizing_and_decorations() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    for css in [
        "padding:0 10px",
        "padding:0 10%",
        "border-left:5px solid;border-right:5px solid",
        "box-sizing:border-box;padding:0 10px;border-left:5px solid;border-right:5px solid",
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0;width:100px"));
        let block = doc.append_element(
            Some(body),
            "div",
            Some(format!("display:block;width:auto;{css}").as_str()),
        );
        doc.append_element(Some(block), "div", Some("height:1px"));
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 100.0;
        layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

        assert_eq!(doc.nodes[block].layout.size.width, 100.0, "{css}");
    }
}

#[test]
fn authored_auto_block_width_propagates_content_width_to_auto_descendants() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;margin:0;width:100px"),
    );
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:auto;padding:0 10px"),
    );
    let inner = doc.append_element(Some(outer), "div", Some("display:block;width:auto"));
    doc.append_element(Some(inner), "div", Some("height:1px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    assert_eq!(doc.nodes[outer].layout.size.width, 100.0);
    assert_eq!(doc.nodes[inner].layout.size.width, 80.0);
}

#[test]
fn authored_auto_block_width_min_width_is_preserved_for_auto_descendants() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;margin:0;width:100px"),
    );
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:auto;min-width:100px;padding:0 10px"),
    );
    let inner = doc.append_element(Some(outer), "div", Some("display:block;width:auto"));
    doc.append_element(Some(inner), "div", Some("height:1px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    assert_eq!(doc.nodes[outer].layout.size.width, 120.0);
    assert_eq!(doc.nodes[inner].layout.size.width, 100.0);
}

#[test]
fn authored_auto_block_width_max_width_is_propagated_to_auto_descendants() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;margin:0;width:100px"),
    );
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:auto;max-width:50px;padding:0 10px"),
    );
    let inner = doc.append_element(Some(outer), "div", Some("display:block;width:auto"));
    doc.append_element(Some(inner), "div", Some("height:1px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    assert_eq!(doc.nodes[outer].layout.size.width, 70.0);
    assert_eq!(doc.nodes[inner].layout.size.width, 50.0);
}

#[test]
fn authored_auto_block_width_constraints_follow_border_box_sizing() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    for (constraint, outer_width, inner_width) in [
        ("min-width:120px", 120.0, 100.0),
        ("max-width:80px", 80.0, 60.0),
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;margin:0;width:100px"),
        );
        let outer = doc.append_element(
            Some(body),
            "div",
            Some(
                format!(
                    "display:block;width:auto;box-sizing:border-box;padding:0 10px;{constraint}"
                )
                .as_str(),
            ),
        );
        let inner = doc.append_element(Some(outer), "div", Some("display:block;width:auto"));
        doc.append_element(Some(inner), "div", Some("height:1px"));

        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 100.0;
        layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

        assert_eq!(doc.nodes[outer].layout.size.width, outer_width);
        assert_eq!(doc.nodes[inner].layout.size.width, inner_width);
    }
}

#[test]
fn a_block_whose_height_follows_from_its_ratio_is_sliced_into_definite_height_columns() {
    let (doc, _, children) = lineless_fixture(
        "display:block;width:100px;height:100px;columns:4;column-gap:0;column-fill:auto",
        &["display:block;width:25px;aspect-ratio:1/16"],
    );
    assert_eq!(
        fragment_rects(&doc, children[0]),
        vec![
            (0, 0.0, 0.0, 100.0),
            (1, 25.0, 0.0, 100.0),
            (2, 50.0, 0.0, 100.0),
            (3, 75.0, 0.0, 100.0)
        ]
    );
}

#[test]
fn a_block_whose_height_follows_from_its_ratio_is_balanced_across_the_columns() {
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:100px;columns:4;column-gap:0",
        &["display:block;width:25px;aspect-ratio:1/16"],
    );
    assert_eq!(doc.nodes[parent].layout.size.height, 100.0);
    assert_eq!(
        fragment_rects(&doc, children[0]),
        vec![
            (0, 0.0, 0.0, 100.0),
            (1, 25.0, 0.0, 100.0),
            (2, 50.0, 0.0, 100.0),
            (3, 75.0, 0.0, 100.0)
        ]
    );
}

#[test]
fn a_block_that_fills_the_column_takes_its_ratio_height_from_the_column_width() {
    let (doc, parent, children) = lineless_fixture(
        "display:block;width:200px;columns:2;column-gap:0",
        &["display:block;aspect-ratio:2/1"],
    );
    // 50px tall at the 100px width of a column, balanced into two columns.
    assert_eq!(doc.nodes[parent].layout.size.height, 25.0);
    assert_eq!(
        fragment_rects(&doc, children[0]),
        vec![(0, 0.0, 0.0, 25.0), (1, 100.0, 0.0, 25.0)]
    );
}

#[test]
fn authored_box_reads_what_the_style_view_reads() {
    let close = |a: f32, b: f32| (a - b).abs() <= 1e-3;
    let close_option = |a: Option<f32>, b: Option<f32>| match (a, b) {
        (Some(a), Some(b)) => close(a, b),
        (a, b) => a == b,
    };
    // `(tag, css)` of a box inside a 200px wide parent. The parent and the
    // body are plain blocks. An inline box is not asked: no size applies to
    // it, and the width table leaves it out.
    let cases = [
        ("div", ""),
        ("div", "box-sizing:border-box;padding:10px;border:3px solid"),
        ("div", "padding:10%;border:2px solid"),
        (
            "div",
            "padding:calc(5px + 10%) calc(2px + 1%);border:1px solid",
        ),
        ("div", "padding-left:-3px"),
        ("div", "border-left:4px solid;border-right:6px solid"),
        (
            "div",
            "border-left:4px solid;border-right:6px solid;width:50px",
        ),
        (
            "div",
            "border-left:4px solid;border-right:6px solid;padding-top:3px",
        ),
        (
            "div",
            "border-left:4px solid;border-right:6px solid;padding-top:0%",
        ),
        ("div", "border-left:4px solid;border-top:1px solid"),
        ("div", "min-width:30px;max-width:80px"),
        ("div", "min-width:25%;max-width:calc(50% - 4px)"),
        ("div", "min-width:min-content;max-width:fit-content"),
        ("div", "min-width:max-content;max-width:max-content"),
        ("div", "min-width:auto;max-width:none"),
        ("div", "float:left"),
        ("div", "float:right"),
        ("div", "float:none"),
        ("div", "float:inline-start"),
        ("div", "float:inline-end"),
        ("div", "float:footnote"),
        ("div", "aspect-ratio:2"),
        ("div", "aspect-ratio:auto 3/2"),
        ("div", "aspect-ratio:auto"),
        ("div", "contain:size;aspect-ratio:2"),
        ("div", "contain:size;width:50px;aspect-ratio:auto 2"),
        ("div", "contain:inline-size;aspect-ratio:2"),
        ("img", "width:30px"),
        ("img", "width:30px;height:20px"),
        ("img", "width:auto;height:auto"),
        (
            "div",
            "writing-mode:vertical-rl;border-left:4px solid;border-right:6px solid",
        ),
        ("div", "writing-mode:vertical-lr;width:50px;aspect-ratio:2"),
        (
            "div",
            "width:min-content;border-left:4px solid;border-right:6px solid",
        ),
        (
            "div",
            "width:max-content;border-left:4px solid;border-right:6px solid",
        ),
        (
            "div",
            "width:fit-content;border-left:4px solid;border-right:6px solid",
        ),
        (
            "div",
            "display:inline-block;width:max-content;border-left:4px solid",
        ),
        (
            "div",
            "display:flex;width:max-content;border-left:4px solid",
        ),
        (
            "div",
            "display:table;width:min-content;border-left:4px solid",
        ),
        (
            "img",
            "width:min-content;border-left:4px solid;border-right:6px solid",
        ),
        (
            "img",
            "width:max-content;border-left:4px solid;border-right:6px solid",
        ),
        (
            "img",
            "writing-mode:vertical-rl;inline-size:max-content;aspect-ratio:2",
        ),
        (
            "img",
            "writing-mode:vertical-rl;inline-size:max-content;contain:size;aspect-ratio:2",
        ),
        (
            "div",
            "writing-mode:vertical-rl;inline-size:max-content;contain:size;aspect-ratio:2",
        ),
        ("div", "contain:size;width:min-content;aspect-ratio:2"),
        (
            "div",
            "contain:size;width:fit-content;height:fit-content;aspect-ratio:2",
        ),
        (
            "div",
            "display:inline-block;contain:size;width:max-content;aspect-ratio:2",
        ),
        (
            "div",
            "writing-mode:vertical-rl;contain:size;height:min-content;aspect-ratio:2",
        ),
        (
            "div",
            "writing-mode:vertical-rl;contain:size;width:100px;height:fit-content;aspect-ratio:2",
        ),
        (
            "div",
            "writing-mode:vertical-rl;height:max-content;border-top:4px solid",
        ),
        ("div", "padding:max(3px, 10%) min(40px, 20%)"),
    ];
    for (tag, css) in cases {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let parent = doc.append_element(Some(body), "div", Some("display:block;width:200px"));
        let boxed = doc.append_element(
            Some(parent),
            tag,
            Some(format!("display:block;{css}").as_str()),
        );
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade Ok");
        let mut tree = LayoutSession::with_cascade(&mut doc, &cascade);
        apply_computed_to_style_in_session(&mut tree, &cascade).expect("styles");
        let view = tree.query_style(boxed, ReadRole::CoreContainer);
        let authored = AuthoredBox::new(&tree, &cascade, boxed);
        let ctx = format!("{tag} {{{css}}}");

        assert_eq!(
            authored.is_border_box(),
            view.box_sizing() == BoxSizing::BorderBox,
            "box-sizing of {ctx}"
        );
        assert_eq!(
            authored.is_floated(),
            view.float().is_floated(),
            "float of {ctx}"
        );
        assert_eq!(
            authored.is_replaced(),
            view.is_replaced(),
            "replaced of {ctx}"
        );
        assert_eq!(
            authored.has_preferred_aspect_ratio(),
            view.aspect_ratio().is_some(),
            "aspect ratio of {ctx}"
        );
        for basis in [0.0, 37.5, 200.0, f32::INFINITY] {
            let padding = view.padding();
            let border = view.border();
            let edges = multicol_resolve_inset(&tree, padding.left, basis)
                + multicol_resolve_inset(&tree, padding.right, basis)
                + multicol_resolve_inset(&tree, border.left, basis)
                + multicol_resolve_inset(&tree, border.right, basis);
            assert!(
                close(authored.horizontal_edges(basis), edges),
                "horizontal edges of {ctx} against {basis}"
            );
            assert!(
                close_option(
                    authored.min_width(basis),
                    multicol_definite_dimension(&tree, view.min_size().width.into(), Some(basis))
                ),
                "min-width of {ctx} against {basis}"
            );
            assert!(
                close_option(
                    authored.max_width(basis),
                    multicol_definite_dimension(&tree, view.max_size().width.into(), Some(basis))
                ),
                "max-width of {ctx} against {basis}"
            );
        }
    }
}

/// A chain of `depth` column containers with a definite height, each in the
/// one above, around some text, and the containers from the outermost in.
fn nested_columns_with_a_height(depth: usize) -> (Document, Vec<usize>) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let mut parent = body;
    let mut containers = Vec::new();
    for _ in 0..depth {
        parent = doc.append_element(
            Some(parent),
            "div",
            Some("display:block;column-count:2;column-gap:10px;height:5000px"),
        );
        containers.push(parent);
    }
    doc.append_text(parent, "text");
    (doc, containers)
}

/// Lays the document out on a page of the given size in Ahem.
fn lay_out_in_ahem(doc: &mut Document, width: f32, height: f32) {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    doc.set_font_collection(crate::layout::test_support::ifc_ahem_fonts());
    let rules = build_rule_tree(doc);
    let cascade = cascade(doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = width;
    page.height = height;
    layout_single_page(doc, &cascade, page).expect("layout Ok");
}

/// The width the lines of the paragraph were last broken at.
fn lines_broken_at(doc: &Document, paragraph: usize) -> f32 {
    doc.nodes[paragraph]
        .ifc
        .as_ref()
        .and_then(|root| root.lines.as_ref())
        .expect("lines of the paragraph")
        .width
}

/// Text that takes several lines of Ahem in a column of 395px.
const COLUMN_TEXT: &str = "beta zeta sigma xi xi sigma beta beta nu omicron mu mu sigma sigma alpha \
    lambda gamma theta delta mu mu delta nu delta mu pi lambda beta mu gamma lambda pi eta eta epsilon";

#[test]
fn nested_columns_with_a_height_are_laid_out_once_per_level() {
    // Each container with a height laid its children out across its whole
    // width and again in its columns, once for each layout of the container
    // above, so the layouts doubled with every level: a chain of twelve took
    // 1779 of them.
    let depth = 12;
    let (mut doc, containers) = nested_columns_with_a_height(depth);
    crate::layout::test_support::MULTICOL_LAYOUTS.with(|count| count.set(0));
    lay_out_in_ahem(&mut doc, 800.0, 600.0);
    let layouts = crate::layout::test_support::MULTICOL_LAYOUTS.with(std::cell::Cell::get);
    assert!(
        layouts <= 8 * depth,
        "{layouts} layouts of {depth} containers"
    );

    // Every container is as tall as it states, and as wide as a column of the
    // one above while that is wide enough to tell.
    let mut width = 800.0;
    for (level, &container) in containers.iter().enumerate() {
        let size = doc.nodes[container].layout.size;
        assert!((size.height - 5000.0).abs() < 0.01, "{size:?}");
        if level < 5 {
            assert!((size.width - width).abs() < 0.01, "{size:?} in {width}");
        }
        width = (width - 10.0) / 2.0;
    }
}

#[test]
fn text_in_columns_of_a_container_laid_out_again_takes_the_width_of_its_column() {
    // The columns of the outer container lay the container with a height out
    // again; the text in it is laid out at the width of its own columns, not
    // at the one the first layout across the whole width gave it.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
    let outer = doc.append_element(Some(body), "div", Some("display:block;column-count:1"));
    let columns = doc.append_element(
        Some(outer),
        "div",
        Some("display:block;column-count:2;column-gap:10px;height:200px"),
    );
    let block = doc.append_element(Some(columns), "div", Some("display:block"));
    doc.append_text(block, COLUMN_TEXT);
    lay_out_in_ahem(&mut doc, 800.0, 600.0);
    assert_eq!(doc.nodes[block].layout.size.width, 395.0);
    assert_eq!(lines_broken_at(&doc, block), 395.0);
}

#[test]
fn text_in_columns_laid_out_after_a_skipped_container_is_laid_out_again() {
    // The container with a height inside the first one is left for the layout
    // in columns, so the paragraphs beside it were laid out across the whole
    // width in between: what the caches kept of them for the width of a
    // column no longer holds, and the lines would keep that width.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:1;height:500px"),
    );
    let wrapper = doc.append_element(Some(outer), "div", Some("display:block"));
    let middle = doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;column-count:2;column-gap:10px"),
    );
    doc.append_element(
        Some(middle),
        "div",
        Some("display:block;column-count:2;column-gap:10px;height:60px"),
    );
    let paragraph = doc.append_element(Some(middle), "div", Some("display:block"));
    doc.append_text(paragraph, COLUMN_TEXT);
    lay_out_in_ahem(&mut doc, 800.0, 600.0);
    assert_eq!(doc.nodes[paragraph].layout.size.width, 395.0);
    assert_eq!(lines_broken_at(&doc, paragraph), 395.0);
}

/// A part of the content of a column container: lines of text in Ahem 20px
/// high, a paragraph of that many lines, a column spanner of 20px with more
/// style, or a box with a style.
enum Part<'a> {
    Lines(usize),
    Paragraph(usize),
    Spanner(&'a str),
    Box(&'a str),
}

/// A column container of 100px with two columns whose own content is `parts`,
/// in a document of its own. The container, and the boxes among the parts in
/// order.
fn column_container(container_css: &str, parts: &[Part<'_>]) -> (Document, usize, Vec<usize>) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:20px/20px Ahem"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some(
            format!(
                "display:block;width:100px;column-count:2;column-gap:20px;orphans:1;widows:1;{container_css}"
            )
            .as_str(),
        ),
    );
    let mut boxes = Vec::new();
    for part in parts {
        match part {
            Part::Lines(count) => {
                for line in 0..*count {
                    doc.append_text(container, "x");
                    if line + 1 < *count {
                        doc.append_element(Some(container), "br", None::<&str>);
                    }
                }
            }
            Part::Paragraph(count) => {
                let paragraph = doc.append_element(Some(container), "div", Some("display:block"));
                for line in 0..*count {
                    doc.append_text(paragraph, "x");
                    if line + 1 < *count {
                        doc.append_element(Some(paragraph), "br", None::<&str>);
                    }
                }
            }
            Part::Spanner(css) => boxes.push(doc.append_element(
                Some(container),
                "div",
                Some(format!("display:block;column-span:all;height:20px;{css}").as_str()),
            )),
            Part::Box(css) => {
                boxes.push(doc.append_element(Some(container), "div", Some(*css)));
            }
        }
    }
    (doc, container, boxes)
}

/// The line ranges of the paragraph of `container` in its columns, as
/// `(first line, end, column, x, y)`.
fn column_ranges(doc: &Document, container: usize) -> Vec<(usize, usize, usize, f32, f32)> {
    doc.nodes[container]
        .ifc_multicol_fragments()
        .expect("lines in columns")
        .iter()
        .map(|range| {
            (
                range.line_start,
                range.line_end,
                range.fragmentainer,
                range.x,
                range.y,
            )
        })
        .collect()
}

#[test]
fn the_lines_around_a_spanner_fill_the_columns_group_by_group() {
    // Two lines in each column of a group: 40px of columns, the spanner, and
    // 40px of columns again. The lines used to stay in one column.
    let (mut doc, container, boxes) =
        column_container("", &[Part::Lines(4), Part::Spanner(""), Part::Lines(4)]);
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 100.0);
    assert_eq!(
        column_ranges(&doc, container),
        [
            (0, 2, 0, 0.0, 0.0),
            (2, 4, 1, 60.0, 0.0),
            (4, 6, 0, 0.0, 60.0),
            (6, 8, 1, 60.0, 60.0),
        ]
    );
    let layout = doc.nodes[boxes[0]].layout;
    assert_eq!(layout.location.x, 0.0);
    assert_eq!(layout.location.y, 40.0);
    assert_eq!(layout.size.width, 100.0);
    assert_eq!(layout.size.height, 20.0);
}

#[test]
fn a_group_with_one_line_fills_one_column() {
    let (mut doc, container, boxes) =
        column_container("", &[Part::Lines(1), Part::Spanner(""), Part::Lines(3)]);
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [
            (0, 1, 0, 0.0, 0.0),
            (1, 3, 0, 0.0, 40.0),
            (3, 4, 1, 60.0, 40.0),
        ]
    );
    assert_eq!(doc.nodes[boxes[0]].layout.location.y, 20.0);
    assert_eq!(doc.nodes[container].layout.size.height, 80.0);
}

#[test]
fn a_spanner_at_either_end_of_the_lines_has_no_group_on_that_side() {
    let (mut doc, container, boxes) = column_container("", &[Part::Spanner(""), Part::Lines(4)]);
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 2, 0, 0.0, 20.0), (2, 4, 1, 60.0, 20.0)]
    );
    assert_eq!(doc.nodes[boxes[0]].layout.location.y, 0.0);
    assert_eq!(doc.nodes[container].layout.size.height, 60.0);

    let (mut doc, container, boxes) = column_container("", &[Part::Lines(4), Part::Spanner("")]);
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 2, 0, 0.0, 0.0), (2, 4, 1, 60.0, 0.0)]
    );
    assert_eq!(doc.nodes[boxes[0]].layout.location.y, 40.0);
    assert_eq!(doc.nodes[container].layout.size.height, 60.0);
}

#[test]
fn the_margins_of_spanners_separate_them_from_the_groups_around_them() {
    // The margins between two spanners collapse; the ones next to a group stay.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Lines(4),
            Part::Spanner("margin-bottom:10px"),
            Part::Spanner("margin-top:20px"),
            Part::Lines(4),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[boxes[0]].layout.location.y, 40.0);
    assert_eq!(doc.nodes[boxes[1]].layout.location.y, 80.0);
    assert_eq!(column_ranges(&doc, container)[2], (4, 6, 0, 0.0, 100.0));
    assert_eq!(doc.nodes[container].layout.size.height, 140.0);
}

#[test]
fn only_the_group_after_the_last_spanner_fills_its_first_column_under_column_fill_auto() {
    // The group above a spanner is balanced; the last one is filled as
    // it would be without a spanner.
    let (mut doc, container, _) = column_container(
        "column-fill:auto",
        &[Part::Lines(4), Part::Spanner(""), Part::Lines(4)],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [
            (0, 2, 0, 0.0, 0.0),
            (2, 4, 1, 60.0, 0.0),
            (4, 8, 0, 0.0, 60.0),
        ]
    );
}

#[test]
fn the_groups_around_spanners_are_kept_for_the_rules_between_their_columns() {
    let (mut doc, container, _) =
        column_container("", &[Part::Lines(4), Part::Spanner(""), Part::Lines(4)]);
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    let groups: Vec<_> = doc
        .nodes
        .column_results(container)
        .multicol_groups
        .iter()
        .map(|group| {
            (
                group.context.origin_y,
                group.height,
                group.occupied.iter().copied().collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(groups, [(0.0, 40.0, vec![0, 1]), (60.0, 40.0, vec![0, 1])]);
}

#[test]
fn a_paragraph_with_other_boxes_than_spanners_is_not_split_in_groups() {
    // A float, an absolutely positioned box and a block that forces a break
    // in the columns each keep the paragraph in one column.
    for css in [
        "display:block;float:left;width:20px;height:20px",
        "display:block;position:absolute;width:20px;height:20px",
        "display:block;height:20px;break-before:column",
        "display:block;height:20px;break-after:column",
    ] {
        let (mut doc, container, _) = column_container(
            "",
            &[
                Part::Lines(4),
                Part::Box(css),
                Part::Spanner(""),
                Part::Lines(4),
            ],
        );
        lay_out_in_ahem(&mut doc, 180.0, 160.0);
        assert!(
            doc.nodes
                .column_results(container)
                .multicol_groups
                .is_empty(),
            "groups with {css}"
        );
    }
}

/// The box of `node` as `(x, y, width, height)`.
fn box_rect(doc: &Document, node: usize) -> (f32, f32, f32, f32) {
    let layout = doc.nodes[node].layout;
    (
        layout.location.x,
        layout.location.y,
        layout.size.width,
        layout.size.height,
    )
}

#[test]
fn a_block_among_the_lines_of_a_paragraph_moves_to_its_column_with_its_margins() {
    // Two lines and a block with 10px margins fill the first 80px column; the
    // four lines after it fill the second. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Lines(2),
            Part::Box("display:block;height:20px;margin:10px 0"),
            Part::Lines(4),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 2, 0, 0.0, 0.0), (2, 6, 1, 60.0, 0.0)]
    );
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, 50.0, 40.0, 20.0));
    assert_eq!(doc.nodes[container].layout.size.height, 80.0);
}

#[test]
fn a_block_before_or_after_the_lines_of_a_paragraph_takes_its_place_in_the_columns() {
    // Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[Part::Box("display:block;height:20px"), Part::Lines(4)],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 2, 0, 0.0, 20.0), (2, 4, 1, 60.0, 0.0)]
    );
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, 0.0, 40.0, 20.0));

    let (mut doc, container, boxes) = column_container(
        "",
        &[Part::Lines(4), Part::Box("display:block;height:20px")],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 3, 0, 0.0, 0.0), (3, 4, 1, 60.0, 0.0)]
    );
    assert_eq!(box_rect(&doc, boxes[0]), (60.0, 20.0, 40.0, 20.0));
}

#[test]
fn a_block_that_starts_the_columns_keeps_its_top_margin() {
    // No break comes before the block, so its 30px margin stays above it in
    // the first column, whether the columns fill or balance. Values match
    // Chromium.
    let (mut doc, container, boxes) = column_container(
        "height:200px;column-fill:auto",
        &[
            Part::Box("display:block;height:20px;margin-top:30px"),
            Part::Lines(2),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 260.0);
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, 30.0, 40.0, 20.0));
    assert_eq!(column_ranges(&doc, container), [(0, 2, 0, 0.0, 50.0)]);

    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Box("display:block;height:20px;margin-top:30px"),
            Part::Lines(4),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, 30.0, 40.0, 20.0));
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 1, 0, 0.0, 50.0), (1, 4, 1, 60.0, 0.0)]
    );
}

#[test]
fn a_block_that_starts_the_columns_keeps_a_negative_top_margin() {
    // Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "height:200px;column-fill:auto",
        &[
            Part::Box("display:block;height:20px;margin-top:-10px"),
            Part::Lines(2),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 260.0);
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, -10.0, 40.0, 20.0));
    assert_eq!(column_ranges(&doc, container), [(0, 2, 0, 0.0, 10.0)]);
}

#[test]
fn an_empty_block_that_starts_the_columns_leaves_its_margins_below_it() {
    // The margins of the empty block collapse through it, so it stays at the
    // top and the lines start 30px down. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "height:200px;column-fill:auto",
        &[
            Part::Box("display:block;margin-bottom:30px"),
            Part::Lines(2),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 260.0);
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, 0.0, 40.0, 0.0));
    assert_eq!(column_ranges(&doc, container), [(0, 2, 0, 0.0, 30.0)]);

    // With a top margin as well, the margins collapse through it 30px down,
    // where the lines start too.
    let (mut doc, container, boxes) = column_container(
        "height:200px;column-fill:auto",
        &[
            Part::Box("display:block;margin-top:30px;margin-bottom:10px"),
            Part::Lines(2),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 260.0);
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, 30.0, 40.0, 0.0));
    assert_eq!(column_ranges(&doc, container), [(0, 2, 0, 0.0, 30.0)]);
}

#[test]
fn the_margin_below_the_group_before_a_spanner_does_not_reach_the_group_after_it() {
    // The 30px margin below the first block stays in the group above the
    // spanner. Values match Chromium.
    let (mut doc, _, boxes) = column_container(
        "column-count:1",
        &[
            Part::Box("display:block;height:20px;margin-bottom:30px"),
            Part::Spanner("height:10px"),
            Part::Box("display:block;height:20px"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 260.0);
    assert_eq!(box_rect(&doc, boxes[1]), (0.0, 50.0, 100.0, 10.0));
    assert_eq!(box_rect(&doc, boxes[2]), (0.0, 60.0, 100.0, 20.0));
}

#[test]
fn a_block_that_starts_the_group_below_a_spanner_keeps_its_top_margin() {
    // The spanner's 5px bottom margin and the block's 30px top margin do not
    // collapse. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Lines(2),
            Part::Spanner("height:10px;margin-bottom:5px"),
            Part::Box("display:block;height:20px;margin-top:30px"),
            Part::Lines(4),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 260.0);
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, 20.0, 100.0, 10.0));
    assert_eq!(box_rect(&doc, boxes[1]), (0.0, 65.0, 40.0, 20.0));
    assert_eq!(
        column_ranges(&doc, container),
        [
            (0, 1, 0, 0.0, 0.0),
            (1, 2, 1, 60.0, 0.0),
            (2, 3, 0, 0.0, 85.0),
            (3, 6, 1, 60.0, 35.0),
        ]
    );
}

#[test]
fn the_bottom_margin_of_a_block_that_ends_the_columns_counts_toward_their_height() {
    // In one column the 30px margin below the block is part of the content.
    // Values match Chromium.
    let (mut doc, container, _) = column_container(
        "column-count:1",
        &[
            Part::Lines(1),
            Part::Box("display:block;height:20px;margin-bottom:30px"),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 70.0);

    // Balanced columns share the content, margin included, evenly: 130px
    // over two columns of 65px, with the margin cut at the end of the second.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Lines(4),
            Part::Box("display:block;height:20px;margin-bottom:30px"),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 3, 0, 0.0, 0.0), (3, 4, 1, 60.0, 0.0)]
    );
    assert_eq!(box_rect(&doc, boxes[0]), (60.0, 20.0, 40.0, 20.0));
    assert_eq!(doc.nodes[container].layout.size.height, 65.0);
}

#[test]
fn a_negative_bottom_margin_of_a_block_that_ends_the_columns_does_not_shorten_them() {
    // The columns hold the block's border box whole, as in Chromium.
    for fill in ["column-fill:auto", "column-fill:balance"] {
        let (mut doc, container, _) = column_container(
            &format!("column-count:1;{fill}"),
            &[
                Part::Lines(1),
                Part::Box("display:block;height:20px;margin-bottom:-10px"),
            ],
        );
        lay_out_in_ahem(&mut doc, 180.0, 160.0);
        assert_eq!(doc.nodes[container].layout.size.height, 40.0, "{fill}");
    }
}

#[test]
fn a_block_between_lines_with_a_bottom_margin_balances_columns_by_an_even_share() {
    // 40px of lines, the block and its 30px margin, and 40px of lines: 130px
    // over two columns of 65px. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Lines(2),
            Part::Box("display:block;height:20px;margin-bottom:30px"),
            Part::Lines(2),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 2, 0, 0.0, 0.0), (2, 4, 1, 60.0, 0.0)]
    );
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, 40.0, 40.0, 20.0));
    assert_eq!(doc.nodes[container].layout.size.height, 65.0);
}

#[test]
fn a_spanner_below_a_block_with_a_bottom_margin_starts_below_the_balanced_group() {
    // The group of 65px keeps the block's margin, and the spanner's own 5px
    // margin comes after it. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Lines(4),
            Part::Box("display:block;height:20px;margin-bottom:30px"),
            Part::Spanner("height:10px;margin-top:5px"),
            Part::Lines(2),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 260.0);
    assert_eq!(box_rect(&doc, boxes[0]), (60.0, 20.0, 40.0, 20.0));
    assert_eq!(box_rect(&doc, boxes[1]), (0.0, 70.0, 100.0, 10.0));
    assert_eq!(
        column_ranges(&doc, container),
        [
            (0, 3, 0, 0.0, 0.0),
            (3, 4, 1, 60.0, 0.0),
            (4, 5, 0, 0.0, 80.0),
            (5, 6, 1, 60.0, 80.0),
        ]
    );
    assert_eq!(doc.nodes[container].layout.size.height, 100.0);
}

#[test]
fn a_block_among_the_lines_of_a_paragraph_moves_to_its_column_from_the_right() {
    // Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "direction:rtl",
        &[
            Part::Lines(2),
            Part::Box("display:block;height:20px"),
            Part::Lines(4),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [
            (0, 2, 0, 60.0, 0.0),
            (2, 3, 0, 60.0, 60.0),
            (3, 6, 1, 0.0, 0.0),
        ]
    );
    assert_eq!(box_rect(&doc, boxes[0]), (60.0, 40.0, 40.0, 20.0));
}

#[test]
fn a_block_that_avoids_breaks_inside_moves_whole_to_the_next_column() {
    // Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Lines(3),
            Part::Box("display:block;height:40px;break-inside:avoid"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 3, 0, 0.0, 0.0), (3, 4, 1, 60.0, 40.0)]
    );
    assert_eq!(box_rect(&doc, boxes[0]), (60.0, 0.0, 40.0, 40.0));
    // The rules between the columns run beside the column that holds only
    // the block too.
    let occupied: Vec<_> = doc.nodes.column_results(container).multicol_groups[0]
        .occupied
        .iter()
        .copied()
        .collect();
    assert_eq!(occupied, [0, 1]);
}

#[test]
fn a_block_among_the_lines_of_a_paragraph_overflows_short_balanced_columns_in_order() {
    // Balanced columns 40px tall cannot hold the paragraph, so it fills them
    // in turn and goes on in columns past the second. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "height:40px",
        &[
            Part::Lines(2),
            Part::Box("display:block;height:20px"),
            Part::Lines(4),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [
            (0, 2, 0, 0.0, 0.0),
            (2, 3, 1, 60.0, 20.0),
            (3, 5, 2, 120.0, 0.0),
            (5, 6, 3, 180.0, 0.0),
        ]
    );
    assert_eq!(box_rect(&doc, boxes[0]), (60.0, 0.0, 40.0, 20.0));
}

#[test]
fn the_lines_after_a_block_keep_orphans_together_in_the_next_column() {
    // With `orphans: 2` the first line after the block cannot stay alone
    // below it, so the four lines fill the second column. Values match
    // Chromium.
    let (mut doc, container, boxes) = column_container(
        "orphans:2",
        &[Part::Box("display:block;height:50px"), Part::Lines(4)],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(column_ranges(&doc, container), [(0, 4, 1, 60.0, 0.0)]);
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, 0.0, 40.0, 50.0));
    assert_eq!(doc.nodes[container].layout.size.height, 80.0);
}

#[test]
fn a_flex_item_of_columns_with_a_block_among_its_lines_is_as_tall_as_its_columns() {
    // The flex container measures the columns before it lays them out.
    // Values match Chromium.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:20px/20px Ahem"));
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;align-items:flex-start"),
    );
    let columns = doc.append_element(
        Some(flex),
        "div",
        Some("display:block;width:100px;column-count:2;column-gap:20px;orphans:1;widows:1"),
    );
    bare_line(&mut doc, columns);
    doc.append_text(columns, "x");
    let block = doc.append_element(
        Some(columns),
        "div",
        Some("display:block;height:20px;margin:10px 0"),
    );
    for _ in 0..3 {
        bare_line(&mut doc, columns);
    }
    doc.append_text(columns, "x");
    lay_out_in_ahem(&mut doc, 400.0, 400.0);
    assert_eq!(doc.nodes[columns].layout.size.height, 80.0);
    assert_eq!(box_rect(&doc, block), (0.0, 50.0, 40.0, 20.0));
}

#[test]
fn a_block_among_the_lines_of_a_paragraph_fills_definite_columns_in_order() {
    // Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "height:80px;column-fill:auto",
        &[
            Part::Lines(2),
            Part::Box("display:block;height:20px"),
            Part::Lines(4),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [
            (0, 2, 0, 0.0, 0.0),
            (2, 3, 0, 0.0, 60.0),
            (3, 6, 1, 60.0, 0.0),
        ]
    );
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, 40.0, 40.0, 20.0));
}

#[test]
fn a_paragraph_with_a_block_that_holds_a_float_is_not_split_in_groups() {
    // The lines after the block flow around the float where the block was
    // first laid out, so the block cannot move to another column alone.
    let (mut doc, container, boxes) = column_container(
        "",
        &[Part::Lines(4), Part::Box("display:block"), Part::Lines(4)],
    );
    let inner = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    doc.append_element(
        Some(inner),
        "div",
        Some("display:block;float:left;width:20px;height:20px"),
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert!(
        doc.nodes
            .column_results(container)
            .multicol_groups
            .is_empty()
    );
}

#[test]
fn a_paragraph_in_the_columns_of_another_container_is_split_in_groups_too() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:20px/20px Ahem"));
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:300px;column-count:2;column-gap:20px"),
    );
    let inner = doc.append_element(
        Some(outer),
        "div",
        Some("display:block;column-count:2;column-gap:20px"),
    );
    doc.append_text(inner, "x");
    doc.append_element(Some(inner), "br", None::<&str>);
    doc.append_text(inner, "x");
    doc.append_element(
        Some(inner),
        "div",
        Some("display:block;column-span:all;height:20px"),
    );
    doc.append_text(inner, "x");
    lay_out_in_ahem(&mut doc, 400.0, 160.0);
    assert_eq!(doc.nodes.column_results(inner).multicol_groups.len(), 2);
}

#[test]
fn a_container_with_a_height_is_split_in_groups_too() {
    let (mut doc, container, _) = column_container(
        "height:200px",
        &[Part::Lines(4), Part::Spanner(""), Part::Lines(4)],
    );
    lay_out_in_ahem(&mut doc, 180.0, 400.0);
    assert_eq!(doc.nodes.column_results(container).multicol_groups.len(), 2);
}

/// A flex container that aligns its items by their baselines: a box of one
/// line, and a column container whose own content `fill` adds. The offset the
/// box ends up below the top of the column container is how far its baseline
/// lies below the first baseline of the columns.
fn baseline_offset_of_columns(fill: impl FnOnce(&mut Document, usize)) -> f32 {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:20px/20px Ahem"));
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;align-items:baseline;width:300px"),
    );
    let item = doc.append_element(Some(flex), "div", Some("display:block"));
    doc.append_text(item, "x");
    let columns = doc.append_element(
        Some(flex),
        "div",
        Some("display:block;width:100px;column-count:2;column-gap:20px;orphans:1;widows:1"),
    );
    fill(&mut doc, columns);
    lay_out_in_ahem(&mut doc, 400.0, 400.0);
    doc.nodes[item].layout.location.y - doc.nodes[columns].layout.location.y
}

/// A spanner of the column container `columns` with the line "s" in it.
fn text_spanner(doc: &mut Document, columns: usize, css: &str) {
    let spanner = doc.append_element(
        Some(columns),
        "div",
        Some(format!("display:block;column-span:all;{css}").as_str()),
    );
    doc.append_text(spanner, "s");
}

fn bare_line(doc: &mut Document, columns: usize) {
    doc.append_text(columns, "x");
    doc.append_element(Some(columns), "br", None::<&str>);
}

#[test]
fn the_first_baseline_of_columns_is_that_of_a_line_before_the_first_spanner() {
    let offset = baseline_offset_of_columns(|doc, columns| {
        bare_line(doc, columns);
        bare_line(doc, columns);
        text_spanner(doc, columns, "");
        bare_line(doc, columns);
    });
    assert_eq!(offset, 0.0);
}

#[test]
fn the_first_baseline_of_columns_is_that_of_a_spanner_before_the_first_line() {
    // The spanner is 30px below the top of the columns, and the lines are 20px
    // below it.
    let offset = baseline_offset_of_columns(|doc, columns| {
        text_spanner(doc, columns, "margin-top:30px;margin-bottom:20px");
        bare_line(doc, columns);
        bare_line(doc, columns);
    });
    assert_eq!(offset, 30.0);
}

#[test]
fn a_spanner_without_a_baseline_leaves_the_first_baseline_to_the_lines_below_it() {
    let offset = baseline_offset_of_columns(|doc, columns| {
        doc.append_element(
            Some(columns),
            "div",
            Some("display:block;column-span:all;height:30px"),
        );
        bare_line(doc, columns);
        bare_line(doc, columns);
    });
    assert_eq!(offset, 30.0);
}

#[test]
fn the_first_baseline_of_columns_with_blocks_is_the_highest_of_their_columns() {
    // A block with a line 30px down takes the first column, and the lines
    // fill the second from its top: the line at the top gives the baseline.
    // Values match Chromium.
    let offset = baseline_offset_of_columns(|doc, columns| {
        let block = doc.append_element(Some(columns), "div", Some("display:block;margin-top:30px"));
        doc.append_text(block, "s");
        for _ in 0..3 {
            bare_line(doc, columns);
        }
    });
    assert_eq!(offset, 0.0);
    // A block without a baseline and a line below it in the first column, and
    // a block whose line is 10px down at the top of the second.
    let offset = baseline_offset_of_columns(|doc, columns| {
        doc.append_element(Some(columns), "div", Some("display:block;height:40px"));
        doc.append_text(columns, "x");
        let block = doc.append_element(
            Some(columns),
            "div",
            Some("display:block;padding-top:10px;break-inside:avoid"),
        );
        doc.append_text(block, "s");
        doc.append_text(columns, "x");
    });
    assert_eq!(offset, 10.0);
}

#[test]
fn an_inline_block_of_columns_sits_on_the_baseline_of_its_last_line() {
    // Two lines in each group, one in each column, around a spanner of 20px:
    // the last line stands 40px below the top, so its baseline lies 56px
    // below it, and the box beside the columns drops by as much less than
    // that as its own baseline is high.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:20px/20px Ahem"));
    let columns = doc.append_element(
        Some(body),
        "div",
        Some("display:inline-block;width:100px;column-count:2;column-gap:20px;orphans:1;widows:1"),
    );
    bare_line(&mut doc, columns);
    doc.append_text(columns, "x");
    text_spanner(&mut doc, columns, "");
    bare_line(&mut doc, columns);
    doc.append_text(columns, "x");
    let beside = doc.append_element(Some(body), "div", Some("display:inline-block"));
    doc.append_text(beside, "x");
    lay_out_in_ahem(&mut doc, 400.0, 400.0);
    assert_eq!(doc.nodes[columns].layout.location.y, 0.0);
    assert_eq!(doc.nodes[beside].layout.location.y, 40.0);
}

#[test]
fn a_spanner_contains_its_floats() {
    // The spanner is a formatting context of its own, so it is as tall as the
    // float in it and the lines below it start under the float.
    let (mut doc, container, boxes) = column_container(
        "",
        &[Part::Lines(1), Part::Spanner("height:auto"), Part::Lines(2)],
    );
    doc.append_element(
        Some(boxes[0]),
        "div",
        Some("float:left;width:50px;height:40px"),
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[boxes[0]].layout.size.height, 40.0);
    assert_eq!(doc.nodes[container].layout.size.height, 80.0);
    assert_eq!(
        column_ranges(&doc, container)
            .iter()
            .map(|range| range.4)
            .collect::<Vec<_>>(),
        [0.0, 60.0, 60.0]
    );
}

#[test]
fn the_margins_of_the_children_of_a_spanner_stay_inside_it() {
    // The 10px above the child does not collapse through the top of the
    // spanner, which stays 20px below the top of the columns.
    let (mut doc, container, boxes) = column_container(
        "",
        &[Part::Lines(1), Part::Spanner("height:auto"), Part::Lines(2)],
    );
    doc.append_element(
        Some(boxes[0]),
        "div",
        Some("display:block;margin-top:10px;height:20px"),
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    let spanner = doc.nodes[boxes[0]].layout;
    assert_eq!((spanner.location.y, spanner.size.height), (20.0, 30.0));
    assert_eq!(doc.nodes[container].layout.size.height, 70.0);
}

#[test]
fn a_spanner_in_a_relatively_positioned_inline_stays_across_the_columns() {
    // The lines move with the inline element, but the spanner is hoisted out
    // of it and spans the columns where it is, as in Chromium.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:20px/20px Ahem"));
    let columns = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;column-count:2;column-gap:20px;orphans:1;widows:1"),
    );
    let inline = doc.append_element(
        Some(columns),
        "span",
        Some("position:relative;left:10px;top:5px"),
    );
    bare_line(&mut doc, inline);
    doc.append_text(inline, "x");
    let spanner = doc.append_element(
        Some(inline),
        "div",
        Some("display:block;column-span:all;height:20px"),
    );
    bare_line(&mut doc, inline);
    doc.append_text(inline, "x");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    let layout = doc.nodes[spanner].layout;
    assert_eq!(
        (
            layout.location.x,
            layout.location.y,
            layout.size.width,
            layout.size.height
        ),
        (0.0, 20.0, 100.0, 20.0)
    );
}

#[test]
fn a_narrow_spanner_in_columns_sits_where_the_direction_puts_it() {
    // The columns are 100px wide. An over-constrained spanner in a right to
    // left container changes its left margin (CSS 2.2 10.3.3), so it ends
    // 10px from the right edge when it has a margin of 10px there. A spanner
    // that overflows counts its auto margins as zero, so it is over-constrained
    // too and ends at the right edge. In a left to right container it starts
    // at the left one. The same holds with paragraphs around the spanner and
    // with lines of text around it.
    for (direction, css, left) in [
        ("rtl", "width:40px", 60.0),
        ("rtl", "width:40px;margin-right:10px", 50.0),
        ("rtl", "width:40px;margin-left:10px", 60.0),
        ("rtl", "width:40px;margin:0 auto", 30.0),
        ("rtl", "width:40px;margin-left:auto", 60.0),
        ("rtl", "width:40px;margin-right:auto", 0.0),
        ("rtl", "width:140px", -40.0),
        ("rtl", "width:140px;margin:0 auto", -40.0),
        ("ltr", "width:40px", 0.0),
        ("ltr", "width:40px;margin-left:10px", 10.0),
        ("ltr", "width:40px;margin:0 auto", 30.0),
        ("ltr", "width:140px;margin:0 auto", 0.0),
    ] {
        let container_css = format!("direction:{direction}");
        let (mut doc, _, boxes) = column_container(
            &container_css,
            &[Part::Lines(2), Part::Spanner(css), Part::Lines(2)],
        );
        lay_out_in_ahem(&mut doc, 180.0, 160.0);
        assert_eq!(
            doc.nodes[boxes[0]].layout.location.x, left,
            "lines {direction} {css}"
        );
        let (mut doc, _, boxes) = column_container(
            &container_css,
            &[Part::Paragraph(2), Part::Spanner(css), Part::Paragraph(2)],
        );
        lay_out_in_ahem(&mut doc, 180.0, 160.0);
        assert_eq!(
            doc.nodes[boxes[0]].layout.location.x, left,
            "paragraphs {direction} {css}"
        );
    }
}

#[test]
fn a_block_level_spanner_of_any_display_spans_the_columns_of_the_lines_around_it() {
    // Two lines in each column of a group: 40px of columns, the spanner of
    // 20px, and 40px of columns again, whatever the inner display of the box
    // is (CSS Multi-column Layout 1, 6.1).
    for display in ["flow-root", "flex", "grid", "table"] {
        let (mut doc, container, boxes) = column_container(
            "",
            &[
                Part::Lines(4),
                Part::Spanner(format!("display:{display}").as_str()),
                Part::Lines(4),
            ],
        );
        lay_out_in_ahem(&mut doc, 180.0, 160.0);
        assert_eq!(doc.nodes[container].layout.size.height, 100.0, "{display}");
        assert_eq!(
            column_ranges(&doc, container),
            [
                (0, 2, 0, 0.0, 0.0),
                (2, 4, 1, 60.0, 0.0),
                (4, 6, 0, 0.0, 60.0),
                (6, 8, 1, 60.0, 60.0),
            ],
            "{display}"
        );
        let layout = doc.nodes[boxes[0]].layout;
        assert_eq!(
            (layout.location.x, layout.location.y, layout.size.height),
            (0.0, 40.0, 20.0),
            "{display}"
        );
    }
}

#[test]
fn only_a_block_level_box_that_is_in_the_flow_is_a_spanner() {
    for (css, spans) in [
        ("display:block", true),
        ("display:list-item", true),
        ("display:flow-root", true),
        ("display:flex", true),
        ("display:grid", true),
        ("display:table", true),
        ("display:inline-block", false),
        ("display:inline-flex", false),
        ("display:inline-grid", false),
        ("display:inline-table", false),
        ("display:flow-root;float:left", false),
        ("display:flex;position:absolute", false),
    ] {
        let (mut doc, _, boxes) =
            column_container("", &[Part::Lines(2), Part::Spanner(css), Part::Lines(2)]);
        lay_out_in_ahem(&mut doc, 180.0, 160.0);
        assert_eq!(
            with_bridged_session(&mut doc, |session| spanning::is_spanner(session, boxes[0])),
            spans,
            "{css}"
        );
    }
}

/// A document with a container of three 100px columns, 50px high and filled
/// one after another, whose only child is a paragraph of `lines` lines of 10px
/// styled `paragraph_css`. The document, the container and the paragraph.
fn padded_paragraph_columns(paragraph_css: &str, lines: usize) -> (Document, usize, usize) {
    padded_paragraph_columns_in("", paragraph_css, lines)
}

/// [`padded_paragraph_columns`] with `container_css` added to the container's
/// style, after its own.
fn padded_paragraph_columns_in(
    container_css: &str,
    paragraph_css: &str,
    lines: usize,
) -> (Document, usize, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some(
            format!(
                "display:block;width:300px;height:50px;columns:3;column-gap:0;\
                 column-fill:auto;orphans:1;widows:1;{container_css}"
            )
            .as_str(),
        ),
    );
    let paragraph = doc.append_element(
        Some(container),
        "div",
        Some(format!("display:block;{paragraph_css}").as_str()),
    );
    for line in 0..lines {
        doc.append_text(paragraph, "x");
        if line + 1 < lines {
            doc.append_element(Some(paragraph), "br", None::<&str>);
        }
    }
    lay_out_in_ahem(&mut doc, 400.0, 300.0);
    (doc, container, paragraph)
}

/// The line ranges of `paragraph` per column, and the box of each piece with
/// the column window it is clipped to.
#[allow(clippy::type_complexity)]
fn paragraph_pieces(
    doc: &Document,
    paragraph: usize,
) -> (
    Vec<(usize, usize, usize)>,
    Vec<(f32, f32, Option<(f32, f32)>)>,
) {
    let ranges = doc.nodes[paragraph]
        .ifc_multicol_fragments()
        .expect("column ranges")
        .iter()
        .map(|range| (range.line_start, range.line_end, range.fragmentainer))
        .collect();
    let boxes = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == paragraph)
        .map(|fragment| {
            (
                fragment.rect.y,
                fragment.rect.height,
                fragment
                    .fragmentainer_clip
                    .map(|clip| (clip.rect.y, clip.rect.height)),
            )
        })
        .collect();
    (ranges, boxes)
}

/// The top of each line of `paragraph` in column `column`, from the content box
/// of the piece the column holds.
fn line_tops_in_column(doc: &Document, paragraph: usize, column: usize) -> Vec<f32> {
    let rules = raikiri_style::build_rule_tree(doc);
    let cascade = raikiri_style::cascade(doc, &rules).expect("cascade Ok");
    let positioned =
        crate::PositionedLines::new(doc, &cascade, paragraph, Some(column)).expect("lines");
    positioned
        .all_lines()
        .iter()
        .enumerate()
        .filter_map(|(index, line)| Some(positioned.line_offset(index)?.1 + line.block_offset()))
        .collect()
}

#[test]
fn padding_below_the_last_line_moves_that_line_to_the_next_column() {
    // Five lines fill the first column, but the 20px of padding below the
    // last one would not fit: the line goes on with the padding, as in a
    // browser, instead of the padding being cut away.
    let (doc, _, paragraph) = padded_paragraph_columns("padding-bottom:20px;background:green", 5);
    let (ranges, boxes) = paragraph_pieces(&doc, paragraph);
    assert_eq!(ranges, [(0, 4, 0), (4, 5, 1)]);
    // The first piece runs to the end of its column and 20px past it, where
    // its padding would be; the clip cuts that off. The second is the last
    // line and the padding.
    assert_eq!(
        boxes,
        [
            (0.0, 70.0, Some((0.0, 50.0))),
            (0.0, 30.0, Some((0.0, 50.0)))
        ]
    );
    assert_eq!(line_tops_in_column(&doc, paragraph, 1), [0.0]);
}

#[test]
fn padding_above_the_first_line_stays_with_it_and_a_later_piece_begins_above_its_column() {
    // The 20px of padding above takes room in the first column only. The
    // piece in the next column is drawn as the whole box clipped to the
    // column, so its box starts 20px above the column with the lines at its
    // top, and the padding does not show.
    let (doc, _, paragraph) = padded_paragraph_columns("padding-top:20px;background:green", 5);
    let (ranges, boxes) = paragraph_pieces(&doc, paragraph);
    assert_eq!(ranges, [(0, 3, 0), (3, 5, 1)]);
    assert_eq!(
        boxes,
        [
            (0.0, 50.0, Some((0.0, 50.0))),
            (-20.0, 40.0, Some((0.0, 50.0)))
        ]
    );
    // The lines are drawn from the content box of each piece: 20px below the
    // first piece's top, at the top of the second column.
    assert_eq!(line_tops_in_column(&doc, paragraph, 0), [0.0, 10.0, 20.0]);
    assert_eq!(line_tops_in_column(&doc, paragraph, 1), [0.0, 10.0]);
}

#[test]
fn a_middle_piece_has_neither_edge_and_both_fall_outside_its_column() {
    // 15px above (padding and border) and 30px below, eight lines: three
    // lines and the top edge; four lines (a fifth would leave the bottom edge
    // no room, so the last line moves on with it); the last line and the
    // bottom edge.
    let (doc, _, paragraph) = padded_paragraph_columns(
        "padding:10px 0 30px;border-top:5px solid;background:green",
        8,
    );
    let (ranges, boxes) = paragraph_pieces(&doc, paragraph);
    assert_eq!(ranges, [(0, 3, 0), (3, 7, 1), (7, 8, 2)]);
    // Each piece after the first begins 15px above its column, and each that
    // goes on ends 30px below it; the 50px window of the column cuts both.
    assert_eq!(
        boxes,
        [
            (0.0, 80.0, Some((0.0, 50.0))),
            (-15.0, 95.0, Some((0.0, 50.0))),
            (-15.0, 55.0, Some((0.0, 50.0)))
        ]
    );
}

#[test]
fn a_last_line_that_fits_no_column_with_its_edge_breaks_before_the_edge() {
    // The last line and the 60px of padding below it fit no column. The
    // columns break between the lines first, so the last line starts the
    // second column, and then between it and the padding, which goes on alone
    // in the third, as Chromium breaks them. Each piece runs down its column
    // to the edge below the box and the column clips it: the first to the
    // column's end, the second to its line, and the third, which holds the
    // padding, to the padding's end.
    let (doc, _, paragraph) = padded_paragraph_columns("padding-bottom:60px;background:green", 3);
    let (ranges, boxes) = paragraph_pieces(&doc, paragraph);
    assert_eq!(ranges, [(0, 2, 0), (2, 3, 1), (3, 3, 2)]);
    assert_eq!(
        boxes,
        [
            (0.0, 110.0, Some((0.0, 50.0))),
            (0.0, 70.0, Some((0.0, 10.0))),
            (0.0, 60.0, Some((0.0, 60.0)))
        ]
    );
}

#[test]
fn a_paragraph_without_block_edges_keeps_its_box_as_the_lines_it_holds() {
    // No padding or border: the pieces are the lines of each column, as
    // before block edges were sliced.
    let (doc, _, paragraph) = padded_paragraph_columns("background:green", 8);
    let (ranges, boxes) = paragraph_pieces(&doc, paragraph);
    assert_eq!(ranges, [(0, 5, 0), (5, 8, 1)]);
    assert_eq!(boxes[1].0, 0.0);
    assert_eq!(boxes[1].1, 30.0);
}

#[test]
fn a_single_paragraph_enters_the_stream_only_with_padding_or_border() {
    for (css, enters) in [
        ("background:green", false),
        ("padding-left:4px", true),
        ("border-right:2px solid", true),
        ("padding-top:4px", true),
        ("border-bottom:2px solid", true),
        ("padding-top:4px;box-decoration-break:clone", true),
        ("padding-bottom:4px;box-shadow:0 0 2px", true),
        ("padding-left:4px;box-shadow:0 0 2px", true),
        ("padding-bottom:4px;filter:blur(2px)", false),
        ("padding-left:4px;opacity:0.5", false),
    ] {
        let (mut doc, container, _) = padded_paragraph_columns(css, 4);
        assert_eq!(
            with_bridged_session(&mut doc, |session| {
                multicol_has_only_paragraph_children(session, container, false)
            }),
            enters,
            "{css}"
        );
    }
}

#[test]
fn a_single_plain_paragraph_enters_the_stream_when_the_columns_balance() {
    // The planner gives the columns that balance their height, which a lone
    // paragraph needs as well; one with block edges its pieces cannot carry
    // stays out, and one without block edges goes in whatever it paints.
    for (css, enters) in [
        ("background:green", true),
        ("padding-left:4px", true),
        ("padding-left:4px;box-shadow:0 0 2px", true),
        ("padding-top:4px;box-decoration-break:clone", true),
        ("padding-bottom:4px;box-shadow:0 0 2px", true),
        ("padding-bottom:4px;mix-blend-mode:multiply", false),
    ] {
        let (mut doc, container, _) = padded_paragraph_columns(css, 4);
        assert_eq!(
            with_bridged_session(&mut doc, |session| {
                multicol_has_only_paragraph_children(session, container, true)
            }),
            enters,
            "{css}"
        );
    }
    // A lone box of lines with a height of its own is placed by the planner,
    // which breaks it between its lines, whether the columns balance or not.
    let (mut doc, container, _) = padded_paragraph_columns("height:60px", 2);
    for balances in [true, false] {
        assert!(with_bridged_session(&mut doc, |session| {
            multicol_has_only_paragraph_children(session, container, balances)
        }));
    }
}

#[test]
fn a_paragraph_below_a_wrapper_balances_in_a_definite_height_container() {
    // A paragraph below a plain wrapper is balanced like one of the container's
    // own: the columns are as tall as its lines need, up to the height.
    let ranges = |container_css: &str, lines: usize| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
        let container = doc.append_element(
            Some(body),
            "div",
            Some(
                format!(
                    "display:block;width:200px;columns:2;column-gap:0;orphans:1;widows:1;\
                     {container_css}"
                )
                .as_str(),
            ),
        );
        let wrapper = doc.append_element(Some(container), "div", Some("display:block"));
        let paragraph = doc.append_element(Some(wrapper), "div", Some("display:block"));
        for line in 0..lines {
            doc.append_text(paragraph, "x");
            if line + 1 < lines {
                doc.append_element(Some(paragraph), "br", None::<&str>);
            }
        }
        lay_out_in_ahem(&mut doc, 400.0, 300.0);
        paragraph_pieces(&doc, paragraph).0
    };
    assert_eq!(ranges("height:100px", 6), [(0, 3, 0), (3, 6, 1)]);
    assert_eq!(ranges("height:100px", 3), [(0, 2, 0), (2, 3, 1)]);
    // Lines that need all of the height fill it, and go on in an overflow column.
    assert_eq!(ranges("height:20px", 6), [(0, 2, 0), (2, 4, 1), (4, 6, 2)]);
    // `column-fill: auto` fills the columns in turn.
    assert_eq!(ranges("height:100px;column-fill:auto", 6), [(0, 6, 0)]);
}

#[test]
fn a_box_whose_lines_reach_past_its_height_is_not_placed_whole() {
    // The planner places a box of lines with a height of its own whole in a
    // column, so the lines have to lie inside the height; a box whose lines
    // would reach past it keeps the placement it had.
    let build = |text: &[&str]| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
        let container = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:200px;height:100px;columns:2;column-gap:0"),
        );
        let boxes: Vec<usize> = text
            .iter()
            .map(|lines| {
                let child = doc.append_element(
                    Some(container),
                    "div",
                    Some("display:block;height:20px;box-sizing:border-box"),
                );
                for (index, line) in lines.split('/').enumerate() {
                    if index > 0 {
                        doc.append_element(Some(child), "br", None::<&str>);
                    }
                    doc.append_text(child, line);
                }
                child
            })
            .collect();
        lay_out_in_ahem(&mut doc, 400.0, 300.0);
        (doc, boxes)
    };
    // Lines inside the heights: the boxes share the columns at their width.
    let (doc, boxes) = build(&["x/x", "x", "x", "x"]);
    for (index, &child) in boxes.iter().enumerate() {
        assert_eq!(doc.nodes[child].layout.size.width, 100.0, "box {index}");
    }
    let tops: Vec<f32> = boxes
        .iter()
        .map(|&child| doc.nodes[child].layout.location.y)
        .collect();
    assert_eq!(tops, [0.0, 20.0, 0.0, 20.0]);
    // Three lines in a box of 20px: the plan is declined, and the boxes follow
    // one another at the width of a column.
    let (doc, boxes) = build(&["x/x/x", "x"]);
    for &child in &boxes {
        assert_eq!(doc.nodes[child].layout.size.width, 100.0);
        assert_eq!(doc.nodes[child].layout.size.height, 20.0);
    }
    let tops: Vec<f32> = boxes
        .iter()
        .map(|&child| doc.nodes[child].layout.location.y)
        .collect();
    assert_eq!(tops, [0.0, 20.0]);
}

#[test]
fn atomic_inlines_follow_the_piece_of_a_padded_paragraph_to_the_next_column() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:block;width:300px;height:50px;columns:3;column-gap:0;column-fill:auto;\
             orphans:1;widows:1",
        ),
    );
    let paragraph = doc.append_element(
        Some(container),
        "div",
        Some("display:block;padding-top:20px;background:green"),
    );
    let boxes: Vec<_> = (0..5)
        .map(|line| {
            let atomic = doc.append_element(
                Some(paragraph),
                "span",
                Some(
                    "display:inline-block;vertical-align:top;width:10px;height:10px;background:red",
                ),
            );
            if line + 1 < 5 {
                doc.append_element(Some(paragraph), "br", None::<&str>);
            }
            atomic
        })
        .collect();
    lay_out_in_ahem(&mut doc, 400.0, 300.0);

    let (ranges, pieces) = paragraph_pieces(&doc, paragraph);
    assert_eq!(ranges, [(0, 3, 0), (3, 5, 1)]);
    // The atomic inlines of the lines of the second piece are drawn in the
    // second column.
    let atomics: Vec<_> = boxes
        .iter()
        .filter_map(|&atomic| {
            doc.fragment_tree
                .fragments
                .iter()
                .find(|fragment| fragment.node_id == atomic)
        })
        .map(|fragment| {
            (
                fragment.fragmentainer,
                fragment.rect.y,
                fragment
                    .fragmentainer_clip
                    .map(|clip| (clip.rect.y, clip.rect.height)),
            )
        })
        .collect();
    // The second piece begins 20px above its column, so its atomics sit 20px
    // below the piece's top, and the column's window begins 20px into it.
    assert_eq!(pieces[1].0, -20.0);
    assert_eq!(
        atomics,
        [
            (0, 20.0, Some((0.0, 50.0))),
            (0, 30.0, Some((0.0, 50.0))),
            (0, 40.0, Some((0.0, 50.0))),
            (1, 20.0, Some((20.0, 50.0))),
            (1, 30.0, Some((20.0, 50.0))),
        ]
    );
}

#[test]
fn a_piece_that_goes_on_covers_the_gap_under_its_last_line_and_its_edge_below_the_column() {
    // The column is 55px high, so five lines leave a 5px gap under them. The
    // 5px of padding and border below the paragraph must not show at the
    // break: the piece covers the gap and ends 5px below the column, where
    // the clip cuts it off.
    let (doc, _, paragraph) = padded_paragraph_columns_in(
        "height:55px",
        "padding-bottom:3px;border-bottom:2px solid;background:green",
        8,
    );
    let clips = doc
        .layout_fragments()
        .iter()
        .filter(|fragment| fragment.node_id == paragraph)
        .filter_map(|fragment| fragment.fragmentainer_clip)
        .collect::<Vec<_>>();
    assert_eq!(clips.len(), 2);
    assert!(clips.iter().all(|clip| !clip.clip_x && clip.clip_y));
    let (ranges, boxes) = paragraph_pieces(&doc, paragraph);
    assert_eq!(ranges, [(0, 5, 0), (5, 8, 1)]);
    assert_eq!(
        boxes,
        [
            (0.0, 60.0, Some((0.0, 55.0))),
            (0.0, 35.0, Some((0.0, 55.0)))
        ]
    );
}

#[test]
fn widows_pull_more_lines_to_the_next_column_when_the_bottom_edge_moves_the_last_one() {
    // The edge below the last line does not fit under the five lines of the
    // first column, so the last line moves on with it; two widows then need
    // another line, and the first column keeps three.
    let (doc, _, paragraph) =
        padded_paragraph_columns_in("widows:2", "padding-bottom:20px;background:green", 5);
    let (ranges, boxes) = paragraph_pieces(&doc, paragraph);
    assert_eq!(ranges, [(0, 3, 0), (3, 5, 1)]);
    assert_eq!(
        boxes,
        [
            (0.0, 70.0, Some((0.0, 50.0))),
            (0.0, 40.0, Some((0.0, 50.0)))
        ]
    );
}

#[test]
fn orphans_and_widows_yield_in_an_empty_column_to_the_lines_of_a_padded_paragraph() {
    // Two lines fit the first column and would leave one for the next, which
    // widows of 2 and orphans of 2 forbid either way. With nothing else in
    // the column, the lines that fit stay and the last line goes on with its
    // padding.
    let (doc, _, paragraph) = padded_paragraph_columns_in(
        "orphans:2;widows:2;height:100px",
        "padding-bottom:20px;font-size:50px;line-height:50px;background:green",
        3,
    );
    let (ranges, boxes) = paragraph_pieces(&doc, paragraph);
    assert_eq!(ranges, [(0, 2, 0), (2, 3, 1)]);
    assert_eq!(boxes[1], (0.0, 70.0, Some((0.0, 100.0))));
}

/// A container of balanced columns 200px wide holding block paragraphs of the
/// given numbers of 20px lines, 10px apart, with a block of one line below it.
/// Returns the document, the container, the paragraphs and the block below.
fn balanced_paragraphs_in(
    container_css: &str,
    paragraph_css: &str,
    lines: &[usize],
) -> (Document, usize, Vec<usize>, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:20px/20px Ahem"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some(format!("display:block;width:200px;columns:2;column-gap:0;{container_css}").as_str()),
    );
    let paragraphs = lines
        .iter()
        .map(|&count| {
            let paragraph = doc.append_element(
                Some(container),
                "div",
                Some(format!("display:block;margin:0 0 10px;{paragraph_css}").as_str()),
            );
            for line in 0..count {
                doc.append_text(paragraph, "x");
                if line + 1 < count {
                    doc.append_element(Some(paragraph), "br", None::<&str>);
                }
            }
            paragraph
        })
        .collect();
    let below = doc.append_element(Some(body), "div", Some("display:block"));
    doc.append_text(below, "x");
    lay_out_in_ahem(&mut doc, 400.0, 400.0);
    (doc, container, paragraphs, below)
}

#[test]
fn balanced_columns_split_a_paragraph_whose_orphans_and_widows_cannot_both_hold() {
    // Three lines cannot leave two lines on each side of a break. The second
    // paragraph keeps its two orphans in the first column and gives up a
    // widow, which makes the columns 110px high; moving it whole to the next
    // column would need 130px.
    let (doc, container, paragraphs, below) =
        balanced_paragraphs_in("orphans:2;widows:2", "", &[3, 3, 3]);
    let (ranges, _) = paragraph_pieces(&doc, paragraphs[1]);
    assert_eq!(ranges, [(0, 2, 0), (2, 3, 1)]);
    assert_eq!(doc.nodes[container].layout.size.height, 110.0);
    assert_eq!(doc.nodes[below].layout.location.y, 110.0);
    // The last line of the second paragraph tops the second column, and the
    // third paragraph follows it 10px below.
    assert_eq!(line_tops_in_column(&doc, paragraphs[1], 1), [0.0]);
    assert_eq!(doc.nodes[paragraphs[2]].layout.location.y, 30.0);
}

#[test]
fn balanced_columns_move_a_paragraph_whose_first_lines_leave_too_few_orphans() {
    // Only two lines of the second paragraph fit below the first one at the
    // smaller heights, and three orphans need a third.
    for (orphans, widows) in [(3, 1), (3, 3)] {
        let (doc, container, paragraphs, below) = balanced_paragraphs_in(
            &format!("orphans:{orphans};widows:{widows}"),
            "",
            &[3, 3, 3],
        );
        let (ranges, _) = paragraph_pieces(&doc, paragraphs[1]);
        assert_eq!(ranges, [(0, 3, 0)], "{orphans}/{widows}");
        assert_eq!(doc.nodes[container].layout.size.height, 130.0);
        assert_eq!(doc.nodes[below].layout.location.y, 130.0);
    }
}

#[test]
fn balanced_columns_keep_the_orphans_when_the_widows_ask_for_more_than_the_paragraph_has() {
    // Three widows would leave nothing before the break, so a single orphan
    // stays and the other two lines go on.
    let (doc, _, paragraphs, _) = balanced_paragraphs_in("orphans:1;widows:3", "", &[3, 3, 3]);
    let (ranges, _) = paragraph_pieces(&doc, paragraphs[1]);
    assert_eq!(ranges, [(0, 1, 0), (1, 3, 1)]);
}

#[test]
fn columns_filled_in_turn_split_a_paragraph_that_cannot_honor_both_constraints() {
    // The second paragraph has two lines of room below the first, as browsers
    // split it two and one, with the padding wherever its edge falls, and it
    // moves whole when a single line fits. At the top of a column of its own
    // it splits after the two lines the column holds.
    for (css, room, lines, expected) in [
        ("margin:0", 100, [3, 3], vec![(0, 2, 0), (2, 3, 1)]),
        (
            "margin:0;padding-bottom:10px",
            110,
            [3, 3],
            vec![(0, 2, 0), (2, 3, 1)],
        ),
        (
            "margin:0;padding-top:5px",
            110,
            [3, 3],
            vec![(0, 2, 0), (2, 3, 1)],
        ),
        ("margin:0;padding-bottom:10px", 100, [3, 3], vec![(0, 3, 1)]),
        ("margin:0", 40, [2, 3], vec![(0, 2, 1), (2, 3, 2)]),
    ] {
        let (doc, _, paragraphs, _) = balanced_paragraphs_in(
            &format!("columns:3;height:{room}px;column-fill:auto;orphans:2;widows:2"),
            css,
            &lines,
        );
        let (ranges, _) = paragraph_pieces(&doc, paragraphs[1]);
        assert_eq!(ranges, expected, "{css} in {room}px");
    }
}

#[test]
fn a_break_that_honors_both_constraints_stays_where_the_lines_fall() {
    // Four lines split two and two, which orphans and widows of two allow.
    let (doc, _, paragraphs, _) = balanced_paragraphs_in("orphans:2;widows:2", "", &[3, 4, 3]);
    let (ranges, _) = paragraph_pieces(&doc, paragraphs[1]);
    assert_eq!(ranges, [(0, 2, 0), (2, 4, 1)]);
}

/// The line ranges of the second of two paragraphs, the first of one line,
/// in three columns of three lines, filled one after another. A line is 20px
/// and the paragraphs touch.
fn second_paragraph_in_filled_columns(
    orphans: usize,
    widows: usize,
    lines: usize,
) -> Vec<(usize, usize, usize)> {
    let (doc, _, paragraphs, _) = balanced_paragraphs_in(
        &format!("columns:3;height:60px;column-fill:auto;orphans:{orphans};widows:{widows}"),
        "margin:0",
        &[1, lines],
    );
    paragraph_pieces(&doc, paragraphs[1]).0
}

#[test]
fn a_continued_piece_keeps_its_orphans_when_the_widows_cut_falls_short_of_them() {
    // Six lines in columns of three, the first holding another line: the
    // widows cut the second piece at the fourth line, one line into it, which
    // leaves fewer than its two orphans. The piece keeps them and the last
    // lines go on.
    assert_eq!(
        second_paragraph_in_filled_columns(2, 3, 6),
        [(0, 2, 0), (2, 4, 1), (4, 6, 2)]
    );
    // Three orphans and three widows move the paragraph to the next column,
    // where its second piece runs to the column's end for the three orphans.
    assert_eq!(
        second_paragraph_in_filled_columns(3, 3, 7),
        [(0, 3, 1), (3, 6, 2), (6, 7, 3)]
    );
}

#[test]
fn a_continued_piece_runs_to_the_column_end_when_the_widows_cut_is_behind_it() {
    // Four widows of five lines cut at the second line, so the first piece
    // ends there; the second begins at the cut and has no break inside it
    // that could honor them.
    assert_eq!(
        second_paragraph_in_filled_columns(1, 4, 5),
        [(0, 1, 0), (1, 4, 1), (4, 5, 2)]
    );
    assert_eq!(
        second_paragraph_in_filled_columns(1, 5, 7),
        [(0, 2, 0), (2, 5, 1), (5, 7, 2)]
    );
}

#[test]
fn a_continued_piece_ignores_widows_that_do_not_fit_a_column() {
    // Four widows of seven lines need four lines in one column, and the
    // columns hold three, so no break inside the second piece can honor them.
    assert_eq!(
        second_paragraph_in_filled_columns(2, 4, 7),
        [(0, 2, 0), (2, 5, 1), (5, 7, 2)]
    );
}

#[test]
fn a_padded_paragraph_after_another_follows_it_in_columns_with_gaps_and_container_padding() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:block;width:290px;height:50px;padding:5px 7px;columns:3;column-gap:10px;\
             column-fill:auto;orphans:1;widows:1",
        ),
    );
    let plain = doc.append_element(Some(container), "div", Some("display:block"));
    doc.append_text(plain, "x");
    let padded = doc.append_element(
        Some(container),
        "div",
        Some("display:block;padding:20px 0;background:green"),
    );
    for line in 0..4 {
        doc.append_text(padded, "x");
        if line < 3 {
            doc.append_element(Some(padded), "br", None::<&str>);
        }
    }
    lay_out_in_ahem(&mut doc, 400.0, 300.0);

    let (ranges, boxes) = paragraph_pieces(&doc, padded);
    // Below the one-line paragraph, 40px are left: the padding above and two
    // lines. The other two lines and the padding below fill the next column.
    assert_eq!(ranges, [(0, 2, 0), (2, 4, 1)]);
    // The first piece runs from the end of the plain paragraph to the end of
    // its column and the padding below that would be; the second begins 20px
    // above the top of its column, which is 5px below the container's top, and
    // holds two lines between the padding above, cut by the column, and the
    // padding below.
    assert_eq!(
        boxes,
        [
            (15.0, 60.0, Some((5.0, 50.0))),
            (-15.0, 60.0, Some((5.0, 50.0)))
        ]
    );
    let columns: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == padded)
        .map(|fragment| (fragment.fragmentainer, fragment.rect.x))
        .collect();
    assert_eq!(columns, [(0, 7.0), (1, 107.0)]);
}

/// A document with a container of three 100px columns, 50px high and filled
/// one after another, whose children are boxes styled `css`: a box with `lines`
/// lines of 10px, or one with nothing inside it when `lines` is 0. The
/// document, the container and the children.
fn boxes_and_paragraphs_in_columns(children: &[(&str, usize)]) -> (Document, usize, Vec<usize>) {
    boxes_and_paragraphs_in_container("", children)
}

/// [`boxes_and_paragraphs_in_columns`] in a container that `container_css`
/// styles further.
fn boxes_and_paragraphs_in_container(
    container_css: &str,
    children: &[(&str, usize)],
) -> (Document, usize, Vec<usize>) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some(
            format!(
                "display:block;width:300px;height:50px;columns:3;column-gap:0;\
                 column-fill:auto;orphans:1;widows:1;{container_css}"
            )
            .as_str(),
        ),
    );
    let ids = children
        .iter()
        .map(|&(css, lines)| {
            let child = doc.append_element(
                Some(container),
                "div",
                Some(format!("display:block;{css}").as_str()),
            );
            for line in 0..lines {
                doc.append_text(child, "x");
                if line + 1 < lines {
                    doc.append_element(Some(child), "br", None::<&str>);
                }
            }
            child
        })
        .collect();
    lay_out_in_ahem(&mut doc, 400.0, 300.0);
    (doc, container, ids)
}

/// The column, top and height of each fragment of `node`.
fn fragment_places(doc: &Document, node: usize) -> Vec<(usize, f32, f32)> {
    doc.fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == node)
        .map(|fragment| {
            (
                fragment.fragmentainer,
                fragment.rect.y,
                fragment.rect.height,
            )
        })
        .collect()
}

#[test]
fn a_sized_box_before_a_padded_paragraph_shares_its_column() {
    // The 20px box takes the top of the first column, so three lines of the
    // paragraph fit under it. The last two lines and the 20px of padding below
    // them fill the next column, as in a browser.
    let (doc, container, children) = boxes_and_paragraphs_in_columns(&[
        ("height:20px;background:green", 0),
        ("padding-bottom:20px;background:green", 5),
    ]);
    assert_eq!(fragment_places(&doc, children[0]), [(0, 0.0, 20.0)]);
    let (ranges, boxes) = paragraph_pieces(&doc, children[1]);
    assert_eq!(ranges, [(0, 3, 0), (3, 5, 1)]);
    assert_eq!(
        boxes,
        [
            (20.0, 50.0, Some((0.0, 50.0))),
            (0.0, 40.0, Some((0.0, 50.0)))
        ]
    );
    // The lines are measured from the content box of each piece, which begins
    // under the sized box in the first column.
    assert_eq!(line_tops_in_column(&doc, children[1], 0), [0.0, 10.0, 20.0]);
    assert_eq!(line_tops_in_column(&doc, children[1], 1), [0.0, 10.0]);
    assert_eq!(fragment_places(&doc, container)[0].2, 50.0);
}

#[test]
fn a_paragraph_without_block_edges_breaks_between_its_lines_after_a_sized_box() {
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("height:20px;background:green", 0),
        ("background:green", 6),
    ]);
    assert_eq!(fragment_places(&doc, children[0]), [(0, 0.0, 20.0)]);
    let (ranges, boxes) = paragraph_pieces(&doc, children[1]);
    assert_eq!(ranges, [(0, 3, 0), (3, 6, 1)]);
    assert_eq!((boxes[0].0, boxes[0].1), (20.0, 30.0));
    assert_eq!((boxes[1].0, boxes[1].1), (0.0, 30.0));
}

#[test]
fn a_sized_box_between_paragraphs_follows_the_first_and_leads_the_second() {
    // Two lines, the 20px box, and one line of the second paragraph fill the
    // first column; its other three lines go to the second.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("background:green", 2),
        ("height:20px;background:green", 0),
        ("background:green", 4),
    ]);
    assert_eq!(fragment_places(&doc, children[1]), [(0, 20.0, 20.0)]);
    let (ranges, boxes) = paragraph_pieces(&doc, children[2]);
    assert_eq!(ranges, [(0, 1, 0), (1, 4, 1)]);
    assert_eq!((boxes[0].0, boxes[0].1), (40.0, 10.0));
    assert_eq!((boxes[1].0, boxes[1].1), (0.0, 30.0));
}

#[test]
fn a_sized_box_that_does_not_fit_under_the_lines_breaks_at_the_column_end() {
    // Ten pixels are left in the first column. Like a browser, the box fills
    // them and continues at the top of the second column.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("background:green", 4),
        ("height:20px;background:green", 0),
    ]);
    assert_eq!(
        fragment_places(&doc, children[1]),
        [(0, 40.0, 10.0), (1, 0.0, 10.0)]
    );
}

#[test]
fn a_sized_box_taller_than_a_column_breaks_and_the_next_paragraph_follows_it() {
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("height:60px;background:green", 0),
        ("background:green", 2),
    ]);
    assert_eq!(
        fragment_places(&doc, children[0]),
        [(0, 0.0, 50.0), (1, 0.0, 10.0)]
    );
    let (ranges, boxes) = paragraph_pieces(&doc, children[1]);
    assert_eq!(ranges, [(0, 2, 1)]);
    assert_eq!((boxes[0].0, boxes[0].1), (10.0, 20.0));
}

#[test]
fn a_sized_box_taller_than_two_columns_fills_the_middle_one() {
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("height:120px;background:green", 0),
        ("background:green", 1),
    ]);
    assert_eq!(
        fragment_places(&doc, children[0]),
        [(0, 0.0, 50.0), (1, 0.0, 50.0), (2, 0.0, 20.0)]
    );
    let (ranges, boxes) = paragraph_pieces(&doc, children[1]);
    assert_eq!(ranges, [(0, 1, 2)]);
    assert_eq!((boxes[0].0, boxes[0].1), (20.0, 10.0));
}

#[test]
fn a_sized_box_between_paragraphs_breaks_between_their_columns() {
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("background:green", 2),
        ("height:60px;background:green", 0),
        ("background:green", 1),
    ]);
    assert_eq!(
        fragment_places(&doc, children[1]),
        [(0, 20.0, 30.0), (1, 0.0, 30.0)]
    );
    let (ranges, boxes) = paragraph_pieces(&doc, children[2]);
    assert_eq!(ranges, [(0, 1, 1)]);
    assert_eq!((boxes[0].0, boxes[0].1), (30.0, 10.0));
}

#[test]
fn a_sized_box_enters_the_stream_only_beside_a_paragraph() {
    for (leaf, paragraph, enters) in [
        ("height:20px", Some("background:green"), true),
        ("height:20px", None, false),
        ("min-height:20px", Some("background:green"), true),
        (
            "height:20px;position:relative;top:5px",
            Some("background:green"),
            true,
        ),
        ("height:20px;margin-top:5px", Some("background:green"), true),
        (
            "height:20px;margin-top:-5px",
            Some("background:green"),
            false,
        ),
        ("height:20px;margin-top:5%", Some("background:green"), false),
        ("height:20px;float:left", Some("background:green"), false),
        (
            "height:20px;overflow:hidden",
            Some("background:green"),
            false,
        ),
        (
            "height:20px;position:absolute",
            Some("background:green"),
            false,
        ),
    ] {
        let mut children = vec![(leaf, 0)];
        children.extend(paragraph.map(|css| (css, 3)));
        let (mut doc, container, _) = boxes_and_paragraphs_in_columns(&children);
        assert_eq!(
            with_bridged_session(&mut doc, |session| {
                multicol_has_only_paragraph_children(session, container, false)
            }),
            enters,
            "{leaf} {paragraph:?}"
        );
    }
}

#[test]
fn a_margin_above_a_paragraph_at_the_start_of_a_column_is_dropped() {
    // The first paragraph fills the column, so the second starts the next one,
    // where the break discards the 20px of its margin.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0 0 5px;background:green", 5),
        ("margin:20px 0 0;background:green", 2),
    ]);
    assert_eq!(fragment_places(&doc, children[0]), [(0, 0.0, 50.0)]);
    assert_eq!(fragment_places(&doc, children[1]), [(1, 0.0, 20.0)]);
}

#[test]
fn a_margin_above_the_first_paragraph_stays_at_the_top_of_the_first_column() {
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:15px 0;background:green", 2),
        ("margin:0;background:green", 2),
    ]);
    assert_eq!(fragment_places(&doc, children[0]), [(0, 15.0, 20.0)]);
    // 15 + 20 + 15 leaves no room for a line under it, so the second
    // paragraph starts the next column.
    assert_eq!(fragment_places(&doc, children[1]), [(1, 0.0, 20.0)]);
}

#[test]
fn adjoining_margins_of_paragraphs_in_a_column_collapse() {
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0 0 10px;background:green", 1),
        ("margin:20px 0 0;background:green", 1),
        ("margin:0;background:green", 1),
    ]);
    let tops: Vec<_> = children
        .iter()
        .map(|&child| fragment_places(&doc, child))
        .collect();
    assert_eq!(
        tops,
        [[(0, 0.0, 10.0)], [(0, 30.0, 10.0)], [(0, 40.0, 10.0)]]
    );
}

#[test]
fn negative_margins_of_paragraphs_pull_the_next_one_up() {
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0 0 -10px;background:green", 3),
        ("margin:0;background:green", 3),
    ]);
    assert_eq!(fragment_places(&doc, children[0]), [(0, 0.0, 30.0)]);
    assert_eq!(fragment_places(&doc, children[1]), [(0, 20.0, 30.0)]);
}

#[test]
fn a_paragraph_after_a_split_one_keeps_its_margin_below_the_split() {
    // The first paragraph ends 20px down the second column; the 20px margin of
    // the next one keeps it from starting before 40px, where one line fits.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0 0 10px;background:green", 7),
        ("margin:20px 0 0;background:green", 2),
    ]);
    let (ranges, _) = paragraph_pieces(&doc, children[0]);
    assert_eq!(ranges, [(0, 5, 0), (5, 7, 1)]);
    let (ranges, _) = paragraph_pieces(&doc, children[1]);
    assert_eq!(ranges, [(0, 1, 1), (1, 2, 2)]);
    assert_eq!(
        fragment_places(&doc, children[1]),
        [(1, 40.0, 10.0), (2, 0.0, 10.0)]
    );
}

#[test]
fn a_paragraph_under_a_margin_breaks_between_the_lines_that_fit() {
    // The 10px margin leaves two of the four lines in the first column.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0 0 10px;background:green", 2),
        ("margin:0;background:green", 4),
    ]);
    let (ranges, _) = paragraph_pieces(&doc, children[1]);
    assert_eq!(ranges, [(0, 2, 0), (2, 4, 1)]);
    assert_eq!(
        fragment_places(&doc, children[1]),
        [(0, 30.0, 20.0), (1, 0.0, 20.0)]
    );
}

#[test]
fn the_margin_below_the_last_paragraph_does_not_count_against_the_column() {
    // The last paragraph fills the column to its end, and its 20px margin
    // reaches past it, which a container with a height of its own ignores.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0;background:green", 1),
        ("margin:0 0 20px;background:green", 4),
    ]);
    assert_eq!(fragment_places(&doc, children[0]), [(0, 0.0, 10.0)]);
    assert_eq!(fragment_places(&doc, children[1]), [(0, 10.0, 40.0)]);
}

#[test]
fn a_paragraph_with_a_margin_that_is_not_auto_enters_the_stream() {
    for (css, enters) in [
        ("margin:10px 0", true),
        ("margin:-5px 0", true),
        ("margin:0", true),
        ("margin:5% 0", true),
        ("margin:calc(5% + 2px) 0", true),
        ("margin-top:auto", false),
        ("margin-bottom:auto", false),
    ] {
        let (mut doc, container, _) =
            boxes_and_paragraphs_in_columns(&[(css, 3), ("background:green", 3)]);
        assert_eq!(
            with_bridged_session(&mut doc, |session| {
                multicol_has_only_paragraph_children(session, container, false)
            }),
            enters,
            "{css}"
        );
    }
}

#[test]
fn a_paragraph_under_a_margin_splits_with_orphans_ahead_of_widows() {
    // The margin leaves room for two of the three lines, so the second
    // paragraph splits after them, giving up its widows as a browser does,
    // instead of moving to the next column whole.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0 0 10px;orphans:2;widows:2;background:green", 2),
        ("margin:0 0 10px;orphans:2;widows:2;background:green", 3),
    ]);
    let (ranges, _) = paragraph_pieces(&doc, children[1]);
    assert_eq!(ranges, [(0, 2, 0), (2, 3, 1)]);
    assert_eq!(
        fragment_places(&doc, children[1]),
        [(0, 30.0, 20.0), (1, 0.0, 10.0)]
    );
}

#[test]
fn a_margin_and_padding_on_a_paragraph_split_between_the_lines() {
    // The margin sits above the first line in the first column, and the last
    // line goes on with the padding below it in the next.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[(
        "margin-top:10px;padding-bottom:20px;background:green",
        3,
    )]);
    let (ranges, boxes) = paragraph_pieces(&doc, children[0]);
    assert_eq!(ranges, [(0, 2, 0), (2, 3, 1)]);
    assert_eq!(
        boxes.iter().map(|piece| piece.0).collect::<Vec<_>>(),
        [10.0, 0.0]
    );
    assert_eq!(boxes[1].1, 30.0);
}

#[test]
fn the_padding_of_a_paragraph_in_percent_is_a_share_of_the_column_width() {
    // The columns are 100px wide, so the 10% of padding is 10px, not the 30px
    // that a tenth of the container makes. The padded first paragraph is 30px
    // high, and the lines of the second go on under it until the column ends.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("padding-bottom:10%;background:green", 2),
        ("margin:0", 3),
    ]);
    assert_eq!(fragment_places(&doc, children[0]), [(0, 0.0, 30.0)]);
    assert_eq!(
        fragment_places(&doc, children[1]),
        [(0, 30.0, 20.0), (1, 0.0, 10.0)]
    );
    // A paragraph that stands alone goes through the same planner.
    let (doc, _, children) =
        boxes_and_paragraphs_in_columns(&[("padding-top:10%;background:green", 3)]);
    assert_eq!(fragment_places(&doc, children[0]), [(0, 0.0, 40.0)]);
}

#[test]
fn the_margin_above_a_paragraph_in_percent_is_a_share_of_the_column_width() {
    // The 10% is 10px of the 100px column, so the second paragraph starts at
    // 30px and its two lines fit in the first column.
    let (doc, _, children) =
        boxes_and_paragraphs_in_columns(&[("margin:0", 2), ("margin-top:10%", 2)]);
    assert_eq!(column_places(&doc, &children), [[(0, 0.0)], [(0, 30.0)]]);
}

#[test]
fn the_margin_above_a_paragraph_in_calc_is_resolved_against_the_column_width() {
    // 10% of the 100px column and 5px make the margin 15px, so the one line of
    // the second paragraph starts at 35px, under the two lines above it.
    let (doc, _, children) =
        boxes_and_paragraphs_in_columns(&[("margin:0", 2), ("margin-top:calc(10% + 5px)", 1)]);
    assert_eq!(column_places(&doc, &children), [[(0, 0.0)], [(0, 35.0)]]);
}

#[test]
fn a_margin_in_percent_above_a_paragraph_is_cut_where_a_column_breaks() {
    // The first paragraph leaves 10px of the column, which the 10px margin
    // takes, so the three lines of the second go to the next column, at its
    // top: a margin that adjoins a break is discarded.
    let (doc, _, children) = boxes_and_paragraphs_in_container(
        "orphans:2;widows:2",
        &[("margin:0", 4), ("margin-top:10%", 3)],
    );
    assert_eq!(column_places(&doc, &children), [[(0, 0.0)], [(1, 0.0)]]);
}

#[test]
fn a_paragraph_with_a_margin_in_percent_and_padding_splits_between_its_lines() {
    // The margin takes the top 10px of the first column and the padding below
    // the fourth line does not fit under the line, so that line goes on in the
    // next column with the padding, and the paragraph after it starts below.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin-top:10%;padding-bottom:5px;background:green", 4),
        ("margin:0", 2),
    ]);
    let (ranges, boxes) = paragraph_pieces(&doc, children[0]);
    assert_eq!(ranges, [(0, 3, 0), (3, 4, 1)]);
    assert_eq!(
        boxes.iter().map(|piece| piece.0).collect::<Vec<_>>(),
        [10.0, 0.0]
    );
    assert_eq!(column_places(&doc, &children[1..]), [[(1, 15.0)]]);
}

/// A document with a container of three 100px columns, 50px high and filled
/// one after another, whose only child is a paragraph of `text` styled
/// `paragraph_css`. The document and the paragraph.
fn text_paragraph_in_columns(paragraph_css: &str, text: &str) -> (Document, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:block;width:300px;height:50px;columns:3;column-gap:0;column-fill:auto;\
             orphans:1;widows:1",
        ),
    );
    let paragraph = doc.append_element(
        Some(container),
        "div",
        Some(format!("display:block;{paragraph_css}").as_str()),
    );
    doc.append_text(paragraph, text);
    lay_out_in_ahem(&mut doc, 400.0, 300.0);
    (doc, paragraph)
}

#[test]
fn a_lone_paragraph_with_padding_or_border_at_its_sides_breaks_between_its_lines() {
    // The 80px that the padding or the border leaves in a column holds one of
    // the twelve words of four letters, so five lines fill each column. The
    // box is a column wide, not the width of the container.
    let words = ["xxxx"; 12].join(" ");
    for css in ["padding:0 10px", "border-right:20px solid", "padding:0 10%"] {
        let (doc, paragraph) = text_paragraph_in_columns(css, &words);
        let (ranges, _) = paragraph_pieces(&doc, paragraph);
        assert_eq!(ranges, [(0, 5, 0), (5, 10, 1), (10, 12, 2)], "{css}");
        assert_eq!(
            fragment_places(&doc, paragraph),
            [(0, 0.0, 50.0), (1, 0.0, 50.0), (2, 0.0, 20.0)],
            "{css}"
        );
        let widths: Vec<_> = doc
            .fragment_tree
            .fragments
            .iter()
            .filter(|fragment| fragment.node_id == paragraph)
            .map(|fragment| fragment.rect.width)
            .collect();
        assert_eq!(widths, [100.0; 3], "{css}");
    }
}

#[test]
fn the_padding_of_a_paragraph_at_its_sides_in_percent_narrows_its_lines_to_the_column() {
    // The column is 100px wide, so the padding of 10% leaves 80px and the six
    // words fill two lines. A tenth of the container would leave 40px and fill
    // three.
    let (doc, paragraph) = text_paragraph_in_columns("padding:0 10%", "xx x xx x xx x");
    assert_eq!(fragment_places(&doc, paragraph), [(0, 0.0, 20.0)]);
}

/// The column and top of each fragment of the boxes `nodes`, in order.
fn column_places(doc: &Document, nodes: &[usize]) -> Vec<Vec<(usize, f32)>> {
    nodes
        .iter()
        .map(|&node| {
            fragment_places(doc, node)
                .into_iter()
                .map(|(column, top, _)| (column, top))
                .collect()
        })
        .collect()
}

#[test]
fn an_empty_block_among_paragraphs_sits_at_its_collapsed_margin() {
    // The 10px margin below the first paragraph collapses with the 30px above
    // and below the empty box, which takes no room, so the box and the
    // paragraph after it start 30px under the first line.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0 0 10px", 1),
        ("margin:30px 0", 0),
        ("margin:0", 1),
    ]);
    assert_eq!(
        column_places(&doc, &children),
        [[(0, 0.0)], [(0, 40.0)], [(0, 40.0)]]
    );
    // The columns lay the boxes out, at the width of a column.
    let widths: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| children.contains(&fragment.node_id))
        .map(|fragment| fragment.rect.width)
        .collect();
    assert_eq!(widths, [100.0, 100.0, 100.0]);
}

#[test]
fn the_margins_of_an_empty_block_before_the_first_paragraph_stay_in_the_first_column() {
    let (doc, _, children) =
        boxes_and_paragraphs_in_columns(&[("margin:20px 0 30px", 0), ("margin:0", 2)]);
    assert_eq!(column_places(&doc, &children), [[(0, 20.0)], [(0, 30.0)]]);
}

#[test]
fn consecutive_empty_blocks_collapse_their_margins_together() {
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0", 1),
        ("margin:10px 0", 0),
        ("margin:15px 0", 0),
        ("margin:0", 1),
    ]);
    assert_eq!(
        column_places(&doc, &children),
        [[(0, 0.0)], [(0, 20.0)], [(0, 25.0)], [(0, 25.0)]]
    );
}

#[test]
fn negative_margins_of_an_empty_block_pull_the_next_paragraph_up() {
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0 0 10px", 1),
        ("margin:-5px 0", 0),
        ("margin:0", 1),
    ]);
    assert_eq!(
        column_places(&doc, &children),
        [[(0, 0.0)], [(0, 15.0)], [(0, 15.0)]]
    );
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0", 1),
        ("margin:10px 0 -5px", 0),
        ("margin:0", 1),
    ]);
    assert_eq!(
        column_places(&doc, &children),
        [[(0, 0.0)], [(0, 20.0)], [(0, 15.0)]]
    );
}

#[test]
fn an_empty_block_whose_margin_reaches_past_the_column_starts_the_next_one() {
    // The column is full, and the box would sit 20px under its end: it starts
    // the next column, and the break discards the margins around it, so the
    // paragraph after it is at the top too.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0", 5),
        ("margin:20px 0", 0),
        ("margin:5px 0 0", 1),
    ]);
    assert_eq!(
        column_places(&doc, &children),
        [[(0, 0.0)], [(1, 0.0)], [(1, 0.0)]]
    );
}

#[test]
fn an_empty_block_past_the_end_of_the_lines_before_it_is_kept_out_of_the_column() {
    for (lines, margin) in [(3, "margin:25px 0"), (4, "margin:20px 0")] {
        let (doc, _, children) =
            boxes_and_paragraphs_in_columns(&[("margin:0", lines), (margin, 0), ("margin:0", 1)]);
        assert_eq!(
            column_places(&doc, &children),
            [vec![(0, 0.0)], vec![(1, 0.0)], vec![(1, 0.0)]],
            "{lines} {margin}"
        );
    }
}

#[test]
fn an_empty_block_at_the_end_of_the_content_moves_to_the_next_column() {
    let (doc, _, children) =
        boxes_and_paragraphs_in_columns(&[("margin:0", 4), ("margin:20px 0", 0)]);
    assert_eq!(column_places(&doc, &children), [[(0, 0.0)], [(1, 0.0)]]);
}

#[test]
fn an_empty_block_that_lands_exactly_at_the_column_end_stays() {
    let (doc, _, children) =
        boxes_and_paragraphs_in_columns(&[("margin:0", 3), ("margin:20px 0", 0), ("margin:0", 1)]);
    assert_eq!(
        column_places(&doc, &children),
        [[(0, 0.0)], [(0, 50.0)], [(1, 0.0)]]
    );
}

#[test]
fn a_paragraph_that_does_not_fit_under_an_empty_block_starts_the_next_column() {
    // The box sits at 45px, which leaves no room for a line of the next
    // paragraph, so both its lines go to the next column.
    let (doc, _, children) =
        boxes_and_paragraphs_in_columns(&[("margin:0", 3), ("margin:15px 0", 0), ("margin:0", 2)]);
    assert_eq!(
        column_places(&doc, &children),
        [[(0, 0.0)], [(0, 45.0)], [(1, 0.0)]]
    );
    assert_eq!(fragment_places(&doc, children[2]), [(1, 0.0, 20.0)]);
}

#[test]
fn the_margins_of_empty_blocks_stay_cut_until_the_next_paragraph() {
    // The first empty box starts the second column, where its margins and the
    // ones of the paragraph after it are cut. The margins of the second empty
    // box count again below that paragraph.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("margin:0", 5),
        ("margin:20px 0", 0),
        ("margin:0", 1),
        ("margin:30px 0", 0),
        ("margin:0", 1),
    ]);
    assert_eq!(
        column_places(&doc, &children),
        [[(0, 0.0)], [(1, 0.0)], [(1, 0.0)], [(1, 40.0)], [(1, 40.0)]]
    );
}

#[test]
fn balanced_columns_send_an_empty_block_past_a_column_s_end_to_the_next_one() {
    // The columns hold the 70px of the boxes and the margin between them in
    // one column divided by three, and the box 30px under the first paragraph
    // starts the second column, with the paragraph after it.
    let (doc, container, children) = boxes_and_paragraphs_in_container(
        "height:auto;column-fill:balance",
        &[("margin:0", 2), ("margin:30px 0", 0), ("margin:0", 2)],
    );
    assert_eq!(
        column_places(&doc, &children),
        [[(0, 0.0)], [(1, 0.0)], [(1, 0.0)]]
    );
    assert!((fragment_places(&doc, container)[0].2 - 70.0 / 3.0).abs() < 0.001);
}

#[test]
fn balanced_columns_keep_an_empty_block_that_the_last_column_would_overflow() {
    // At 10px the box would start a fourth column. The columns are 20px high,
    // and the box is exactly at their end.
    let (doc, container, children) = boxes_and_paragraphs_in_container(
        "height:auto;column-fill:balance",
        &[
            ("margin:0", 1),
            ("margin:0", 1),
            ("margin:0", 1),
            ("margin:10px 0", 0),
        ],
    );
    assert_eq!(
        column_places(&doc, &children),
        [[(0, 0.0)], [(0, 10.0)], [(1, 0.0)], [(1, 20.0)]]
    );
    assert_eq!(fragment_places(&doc, container)[0].2, 20.0);
}

#[test]
fn the_margins_of_an_empty_block_in_percent_collapse_between_the_paragraphs_around_it() {
    // The 10px above and below the empty box, a tenth of the 100px column,
    // collapse into one gap, so the second paragraph starts 10px under the
    // first one's two lines and stays in the column.
    let (doc, _, children) =
        boxes_and_paragraphs_in_columns(&[("margin:0", 2), ("margin:10% 0", 0), ("margin:0", 2)]);
    assert_eq!(
        column_places(&doc, &children),
        [[(0, 0.0)], [(0, 30.0)], [(0, 30.0)]]
    );
}

#[test]
fn the_margins_of_an_empty_block_in_percent_are_cut_where_a_column_breaks() {
    // The first paragraph fills the column down to 40px, and the margin of the
    // empty box takes the rest, so the box sits at the column's end and the
    // paragraph after it starts the next column at its top.
    let (doc, _, children) = boxes_and_paragraphs_in_container(
        "orphans:2;widows:2",
        &[("margin:0", 4), ("margin:10% 0", 0), ("margin:0", 3)],
    );
    assert_eq!(
        column_places(&doc, &children),
        [[(0, 0.0)], [(0, 50.0)], [(1, 0.0)]]
    );
}

#[test]
fn the_margins_of_a_first_empty_block_in_percent_collapse_through_it() {
    // The margins above and below the box meet at the top of the column and
    // count once, so the paragraph starts 10px down.
    let (doc, _, children) =
        boxes_and_paragraphs_in_columns(&[("margin:10% 0", 0), ("margin:0", 2)]);
    assert_eq!(column_places(&doc, &children), [[(0, 10.0)], [(0, 10.0)]]);
}

#[test]
fn a_block_with_nothing_but_margins_enters_the_stream_only_beside_a_paragraph() {
    for (spacer, paragraph, enters) in [
        ("margin:10px 0", Some("margin:0"), true),
        ("margin:-5px 0", Some("margin:0"), true),
        ("", Some("margin:0"), true),
        ("margin:10px 0", None, false),
        (
            "margin:10px 0;position:relative;top:5px",
            Some("margin:0"),
            true,
        ),
        ("margin:10px 5px", Some("margin:0"), false),
        ("margin:5% 0", Some("margin:0"), true),
        ("margin-top:auto", Some("margin:0"), false),
        ("margin:10px 0;padding-top:5px", Some("margin:0"), false),
        (
            "margin:10px 0;border-bottom:1px solid",
            Some("margin:0"),
            false,
        ),
        // A block with a height is a sized box, which enters the stream
        // with its margins.
        ("margin:10px 0;height:10px", Some("margin:0"), true),
        ("margin:10px 0;float:left", Some("margin:0"), false),
        ("margin:10px 0;clear:both", Some("margin:0"), false),
        ("margin:10px 0;overflow:hidden", Some("margin:0"), false),
        ("margin:10px 0;position:absolute", Some("margin:0"), false),
    ] {
        let mut children = vec![(spacer, 0)];
        children.extend(paragraph.map(|css| (css, 3)));
        let (mut doc, container, _) = boxes_and_paragraphs_in_columns(&children);
        assert_eq!(
            with_bridged_session(&mut doc, |session| {
                multicol_has_only_paragraph_children(session, container, false)
            }),
            enters,
            "{spacer} {paragraph:?}"
        );
    }
}

#[test]
fn balanced_columns_are_as_tall_as_the_content_in_one_column_divided_among_them() {
    // The height is the content in one column, with the margin below the last
    // paragraph, divided by the number of columns, or the least height that
    // holds the paragraphs when that is more. The margin below the last
    // paragraph is not part of what has to fit. With three four-line
    // paragraphs, the height stays at 135px even though the content
    // reaches 140px with that margin.
    for (lines, orphans, widows, height) in [
        (&[2, 2][..], 2, 2, 50.0),
        (&[3, 3], 1, 1, 70.0),
        (&[4, 4], 2, 2, 90.0),
        (&[2, 2, 2], 1, 1, 75.0),
        (&[3, 4, 3], 2, 2, 115.0),
        (&[4, 4, 4], 2, 2, 135.0),
        // 105px divided does not hold the widows, which stretch the columns to
        // the least height that does.
        (&[3, 3, 3], 1, 3, 110.0),
    ] {
        let (doc, container, _, below) =
            balanced_paragraphs_in(&format!("orphans:{orphans};widows:{widows}"), "", lines);
        assert_eq!(
            doc.nodes[container].layout.size.height, height,
            "{lines:?} {orphans}/{widows}"
        );
        assert_eq!(doc.nodes[below].layout.location.y, height, "{lines:?}");
    }
}

#[test]
fn balanced_columns_break_between_the_lines_at_the_height_they_are_divided_to() {
    // Three paragraphs of two lines with 10px between them make 150px, which
    // gives columns of 75px: the second paragraph has room for one of its two
    // lines under the first, and its other line tops the second column.
    let (doc, _, paragraphs, _) = balanced_paragraphs_in("orphans:1;widows:1", "", &[2, 2, 2]);
    let (ranges, _) = paragraph_pieces(&doc, paragraphs[1]);
    assert_eq!(ranges, [(0, 1, 0), (1, 2, 1)]);
    assert_eq!(doc.nodes[paragraphs[2]].layout.location.y, 30.0);
}

#[test]
fn the_margin_below_the_last_balanced_paragraph_does_not_add_to_the_columns() {
    // Two paragraphs of three lines fit 60px columns once each, and their
    // 10px margins make 140px, which is 70px for each column.
    let (doc, container, _, _) = balanced_paragraphs_in("", "", &[3, 3]);
    assert_eq!(doc.nodes[container].layout.size.height, 70.0);
}

/// A 300px container of `columns` columns with no gap, and `container_css`
/// besides, that holds one block of each of `styles`, a float or not, 20px high
/// with no margin unless the style says otherwise. Returns the document, the
/// container and the blocks.
fn floats_in_columns(
    columns: usize,
    container_css: &str,
    styles: &[&str],
) -> (Document, usize, Vec<usize>) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some(
            format!("display:block;width:300px;columns:{columns};column-gap:0;{container_css}")
                .as_str(),
        ),
    );
    let children = styles
        .iter()
        .map(|style| {
            doc.append_element(
                Some(container),
                "div",
                Some(format!("display:block;height:20px;{style}").as_str()),
            )
        })
        .collect();
    lay_out_in_ahem(&mut doc, 400.0, 400.0);
    (doc, container, children)
}

#[test]
fn floats_of_opposite_sides_share_a_line_in_a_column() {
    let (doc, container, floats) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:100px",
            "float:right;width:100px",
            "float:left;width:100px",
        ],
    );
    let at = |index: usize| {
        let location = doc.nodes[floats[index]].layout.location;
        (location.x, location.y)
    };
    assert_eq!(at(0), (0.0, 0.0));
    assert_eq!(at(1), (200.0, 0.0));
    // The third float shares the line too, beside the first.
    assert_eq!(at(2), (100.0, 0.0));
    assert_eq!(doc.nodes[container].layout.size.height, 20.0);
}

#[test]
fn a_float_that_does_not_fit_beside_the_floats_before_it_goes_below_them() {
    let (doc, container, floats) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:200px",
            "float:left;width:200px",
            "float:right;width:50px",
        ],
    );
    let at = |index: usize| {
        let location = doc.nodes[floats[index]].layout.location;
        (location.x, location.y)
    };
    assert_eq!(at(0), (0.0, 0.0));
    assert_eq!(at(1), (0.0, 20.0));
    // The right float joins the line of the second float.
    assert_eq!(at(2), (250.0, 20.0));
    assert_eq!(doc.nodes[container].layout.size.height, 40.0);
}

#[test]
fn a_float_that_clears_goes_below_the_floats_before_it() {
    let (doc, _, floats) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:100px",
            "float:right;width:100px;clear:left",
        ],
    );
    let location = doc.nodes[floats[1]].layout.location;
    assert_eq!((location.x, location.y), (200.0, 20.0));

    // Clearing both sides is cleared by a float of either side.
    let (doc, _, floats) = floats_in_columns(
        1,
        "",
        &[
            "float:right;width:100px",
            "float:left;width:100px;clear:both",
        ],
    );
    assert_eq!(locations(&doc, &floats)[1].1, 20.0);
}

#[test]
fn a_float_with_no_room_on_the_line_is_still_cleared() {
    // A float whose margin box has no width, by its width or by a negative
    // margin, is on the line all the same, so a float that clears it goes below.
    for first in [
        "float:left;width:0",
        "float:left;width:100px;margin-right:-100px",
    ] {
        let (doc, _, floats) =
            floats_in_columns(1, "", &[first, "float:left;clear:left;width:100px"]);
        assert_eq!(locations(&doc, &floats)[1].1, 20.0, "{first}");
    }
}

#[test]
fn floats_that_fit_one_column_stay_in_it_beside_each_other() {
    // Balancing would send the second of two blocks stacked in a column to the
    // next one, but the two floats take one line of the first column.
    let (doc, container, floats) =
        floats_in_columns(2, "", &["float:left;width:60px", "float:left;width:60px"]);
    let at = |index: usize| {
        let location = doc.nodes[floats[index]].layout.location;
        (location.x, location.y)
    };
    assert_eq!(at(0), (0.0, 0.0));
    assert_eq!(at(1), (60.0, 0.0));
    assert_eq!(doc.nodes[container].layout.size.height, 20.0);
}

#[test]
fn white_space_between_floats_does_not_end_their_line() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:300px;columns:1;column-gap:0"),
    );
    let style = "display:block;height:20px;width:100px";
    let left = doc.append_element(
        Some(container),
        "div",
        Some(format!("{style};float:left").as_str()),
    );
    doc.append_text(container, " ");
    let right = doc.append_element(
        Some(container),
        "div",
        Some(format!("{style};float:right").as_str()),
    );
    lay_out_in_ahem(&mut doc, 400.0, 400.0);
    assert_eq!(doc.nodes[left].layout.location.y, 0.0);
    assert_eq!(doc.nodes[right].layout.location.y, 0.0);
    assert_eq!(doc.nodes[right].layout.location.x, 200.0);
}

#[test]
fn an_empty_block_between_floats_ends_their_line_only_when_it_clears() {
    // An empty block has no block size, so a float after it is no lower than the
    // float before it. Clearing puts the block below that float, and the float
    // after it below the block.
    let (doc, _, blocks) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:100px",
            "height:0",
            "float:left;width:100px",
        ],
    );
    assert_eq!(locations(&doc, &blocks)[2], (100.0, 0.0));
    let (doc, _, blocks) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:100px",
            "height:0;clear:both",
            "float:left;width:100px",
        ],
    );
    assert_eq!(doc.nodes[blocks[2]].layout.location.y, 20.0);
}

/// The location of each of `blocks` in the document `doc`.
fn locations(doc: &Document, blocks: &[usize]) -> Vec<(f32, f32)> {
    blocks
        .iter()
        .map(|&block| {
            let location = doc.nodes[block].layout.location;
            (location.x, location.y)
        })
        .collect()
}

#[test]
fn a_clear_of_the_other_side_does_not_end_the_line_and_the_margins_count_in_it() {
    // The right float clears the right side, where there is no float, so it
    // stays on the line of the left floats. Their margins take room too: the
    // second left float starts after the margin box of the first.
    let (doc, _, floats) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:100px;margin:0 10px",
            "float:left;width:100px;margin:0 10px",
            "float:right;width:50px;clear:right",
        ],
    );
    assert_eq!(
        locations(&doc, &floats),
        [(10.0, 0.0), (130.0, 0.0), (250.0, 0.0)]
    );
}

#[test]
fn a_float_that_clears_one_side_goes_beside_the_taller_floats_of_the_other() {
    // Clearing the right side takes the third float below the 20px right float
    // only, not below the 100px left one it fits beside (CSS 2, 9.5.1 rules 5
    // and 6; Chromium puts it at (200, 20)). With every float 20px high there
    // is no difference.
    for (left_height, container_height) in [(100, 100.0), (20, 40.0)] {
        let left = format!("float:left;width:100px;height:{left_height}px");
        let (doc, container, floats) = floats_in_columns(
            1,
            "",
            &[
                left.as_str(),
                "float:right;width:100px",
                "float:right;width:100px;clear:right",
            ],
        );
        assert_eq!(
            locations(&doc, &floats),
            [(0.0, 0.0), (200.0, 0.0), (200.0, 20.0)]
        );
        assert_eq!(doc.nodes[container].layout.size.height, container_height);
    }
    // The left clear goes below the left float and beside the taller right one.
    let (doc, _, floats) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:100px",
            "float:right;width:100px;height:60px",
            "float:left;width:100px;clear:left",
        ],
    );
    assert_eq!(
        locations(&doc, &floats),
        [(0.0, 0.0), (200.0, 0.0), (0.0, 20.0)]
    );
}

#[test]
fn a_float_that_clears_both_sides_goes_below_the_lowest_float() {
    let (doc, container, floats) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:100px;height:100px",
            "float:right;width:100px",
            "float:right;width:100px;clear:both",
        ],
    );
    assert_eq!(locations(&doc, &floats)[2], (200.0, 100.0));
    assert_eq!(doc.nodes[container].layout.size.height, 120.0);
}

#[test]
fn a_float_that_does_not_fit_moves_down_to_the_next_bottom_of_a_float_before_it() {
    // The wide left float has no room beside the right one, and goes down to its
    // bottom, which is above the bottom of the taller left float.
    let (doc, _, floats) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:100px;height:100px",
            "float:right;width:100px",
            "float:left;width:200px",
        ],
    );
    assert_eq!(
        locations(&doc, &floats),
        [(0.0, 0.0), (200.0, 0.0), (100.0, 20.0)]
    );
    // It goes below the first float that is in its way when that is the lowest.
    let (doc, _, floats) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:100px;height:100px",
            "float:left;width:100px",
            "float:right;width:150px",
            "float:left;width:100px;clear:left",
        ],
    );
    assert_eq!(
        locations(&doc, &floats),
        [(0.0, 0.0), (100.0, 0.0), (150.0, 20.0), (0.0, 100.0)]
    );
}

#[test]
fn the_margin_box_of_a_float_that_clears_starts_at_the_bottom_of_the_floats() {
    let (doc, _, floats) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:100px;height:50px",
            "float:right;width:100px;height:10px",
            "float:right;width:100px;height:10px;clear:right;margin:5px 0",
        ],
    );
    assert_eq!(locations(&doc, &floats)[2], (200.0, 15.0));
}

#[test]
fn a_float_with_no_height_goes_beside_the_floats_that_reach_its_top() {
    // Chromium puts it beside the float, and the float after it too.
    let (doc, _, floats) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:100px",
            "float:left;width:100px;height:0",
            "float:left;width:100px",
        ],
    );
    assert_eq!(
        locations(&doc, &floats),
        [(0.0, 0.0), (100.0, 0.0), (100.0, 0.0)]
    );
}

#[test]
fn a_float_with_no_height_that_goes_down_holds_the_top_of_the_floats_after_it() {
    // The empty float has no room beside the first one and goes below it, and
    // the last float does not go up beside the first one (CSS 2, 9.5.1 rule 5).
    let (doc, container, floats) = floats_in_columns(
        1,
        "",
        &[
            "float:left;width:200px",
            "float:left;width:200px;height:0",
            "float:left;width:100px",
        ],
    );
    assert_eq!(
        locations(&doc, &floats),
        [(0.0, 0.0), (0.0, 20.0), (0.0, 20.0)]
    );
    assert_eq!(doc.nodes[container].layout.size.height, 40.0);
}

#[test]
fn balanced_columns_count_floats_that_share_a_line_once() {
    // Four floats make two lines of two, so the columns are 20px high, not
    // 40px, and the second line stands in the second column.
    let (doc, container, floats) = floats_in_columns(
        2,
        "",
        &[
            "float:left;width:60px",
            "float:left;width:60px",
            "float:left;width:60px",
            "float:left;width:60px",
        ],
    );
    assert_eq!(
        locations(&doc, &floats),
        [(0.0, 0.0), (60.0, 0.0), (150.0, 0.0), (210.0, 0.0)]
    );
    assert_eq!(doc.nodes[container].layout.size.height, 20.0);
}

#[test]
fn comparison_widths_supply_the_containing_width_of_descendants() {
    for (source, expected) in [
        ("min(30px, calc(10px + 5%))", 20.0),
        ("max(10px, 5%)", 10.0),
        ("clamp(5px, calc(10px + 5%), 15px)", 15.0),
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", None::<&str>);
        let container = doc.append_element(Some(body), "div", Some("display:block;width:200px"));
        let sized = doc.append_element(
            Some(container),
            "div",
            Some(format!("display:block;width:{source}").as_str()),
        );
        let child = doc.append_element(Some(sized), "div", Some("display:block;width:50%"));
        let text = doc.append_text(child, "text");
        let cascade = cascaded(&doc);
        let facts = AncestorFacts::new(&doc, &cascade, 800.0);
        assert_eq!(facts.content_width[sized], expected, "{source}");
        assert_eq!(facts.content_width[child], expected / 2.0, "{source}");
        assert_eq!(
            facts.authored_containing_width(text),
            Some(expected / 2.0),
            "{source}"
        );
    }
}

#[test]
fn authored_comparison_limits_resolve_against_the_requested_basis() {
    let mut doc = Document::new();
    let id = doc.append_element(
        Some(0),
        "div",
        Some("min-width:min(30px,calc(10px + 5%));max-width:max(20px,10%)"),
    );
    let cascade = cascaded(&doc);
    let authored = AuthoredBox::new(&doc, &cascade, id);
    assert_eq!(authored.min_width(100.0), Some(15.0));
    assert_eq!(authored.max_width(100.0), Some(20.0));
    assert_eq!(authored.min_width(1000.0), Some(30.0));
    assert_eq!(authored.max_width(1000.0), Some(100.0));
}

#[test]
fn a_text_bearing_multicol_item_keeps_the_flex_cross_size() {
    for container in ["height:50px", "aspect-ratio:2/1"] {
        for decoration in [
            "",
            "padding:5px;border:2px solid",
            "box-sizing:border-box;padding:5px;border:2px solid",
        ] {
            for content_height in [10, 80, 120] {
                let mut doc = Document::new();
                crate::layout::test_support::with_ahem(&mut doc);
                let html = doc.append_element(Some(0), "html", None::<&str>);
                let body =
                    doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
                let flex = doc.append_element(
                    Some(body),
                    "div",
                    Some(format!("display:flex;width:100px;{container}")),
                );
                let item = doc.append_element(
                    Some(flex),
                    "div",
                    Some(format!("display:block;width:100%;columns:2;{decoration}")),
                );
                let child = doc.append_element(
                    Some(item),
                    "div",
                    Some(format!("display:block;height:{content_height}px")),
                );
                doc.append_text(child, "AAAA");
                layout_nested_flex_float_fixture(&mut doc);
                assert_eq!(
                    doc.nodes[flex].layout.size.height, 50.0,
                    "{container};{decoration};{content_height}"
                );
                assert_eq!(
                    doc.nodes[item].layout.size.height, 50.0,
                    "{container};{decoration};{content_height}"
                );
                let root = doc
                    .fragment_tree
                    .fragments
                    .iter()
                    .find(|fragment| fragment.node_id == item && fragment.parent.is_none())
                    .unwrap();
                assert_eq!(
                    root.rect.height, 50.0,
                    "fragment: {container};{decoration};{content_height}"
                );
            }
        }
    }
}

#[test]
fn content_sized_text_bearing_multicol_items_still_balance_their_height() {
    for (container, item_style) in [
        ("height:auto", ""),
        ("", "margin-top:auto"),
        ("", "margin-bottom:auto"),
        ("", "margin-block:auto"),
        ("", "align-self:flex-start"),
        ("align-items:flex-start", ""),
    ] {
        let mut doc = Document::new();
        crate::layout::test_support::with_ahem(&mut doc);
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
        let flex = doc.append_element(
            Some(body),
            "div",
            Some(format!("display:flex;width:100px;height:50px;{container}")),
        );
        let item = doc.append_element(
            Some(flex),
            "div",
            Some(format!("display:block;width:100%;columns:2;{item_style}")),
        );
        for _ in 0..2 {
            let child = doc.append_element(Some(item), "div", Some("display:block;height:10px"));
            doc.append_text(child, "AAAA");
        }
        layout_nested_flex_float_fixture(&mut doc);
        assert_eq!(
            doc.nodes[item].layout.size.height, 10.0,
            "{container};{item_style}"
        );
    }
}

#[test]
fn a_sliced_box_keeps_its_whole_block_size() {
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("height:60px;background:green", 0),
        ("background:green", 2),
    ]);
    assert_eq!(doc.nodes[children[0]].layout.size.height, 60.0);
}

#[test]
fn a_sized_box_that_avoids_breaks_goes_whole_to_the_next_column() {
    // A browser keeps a box with `break-inside: avoid` whole.
    for avoid in ["avoid", "avoid-column"] {
        let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
            ("background:green", 4),
            (
                format!("height:20px;break-inside:{avoid};background:green").as_str(),
                0,
            ),
        ]);
        assert_eq!(
            fragment_places(&doc, children[1]),
            [(1, 0.0, 20.0)],
            "{avoid}"
        );
    }
}

#[test]
fn a_sliced_box_with_a_border_slices_it_at_the_break() {
    // Each piece paints the whole 60px box, moved up by what the pieces
    // before it took, and the column clips it, so no border shows where the
    // box breaks.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        (
            "height:60px;box-sizing:border-box;border:2px solid red;background:green",
            0,
        ),
        ("background:green", 2),
    ]);
    let pieces: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == children[0])
        .collect();
    let rects: Vec<_> = pieces
        .iter()
        .map(|piece| (piece.fragmentainer, piece.rect.y, piece.rect.height))
        .collect();
    assert_eq!(rects, [(0, 0.0, 60.0), (1, -50.0, 60.0)]);
    for piece in &pieces {
        let clip = piece.fragmentainer_clip.expect("a cut box is clipped");
        assert_eq!((clip.rect.y, clip.rect.height), (0.0, 50.0));
    }
    let (ranges, boxes) = paragraph_pieces(&doc, children[1]);
    assert_eq!(ranges, [(0, 2, 1)]);
    assert_eq!(boxes[0].0, 10.0);
}

#[test]
fn a_sized_box_cut_into_too_many_pieces_is_left_to_the_other_strategies() {
    // A box far taller than the columns would take more pieces than the
    // planner cuts; layout still ends.
    let (doc, _, children) = boxes_and_paragraphs_in_columns(&[
        ("background:green", 1),
        ("height:300000000px;background:green", 0),
    ]);
    assert!(fragment_places(&doc, children[1]).len() < 1024);
}

#[test]
fn a_sliced_box_stops_layout_when_its_pieces_reach_the_fragment_limit() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    // Every limit below the fragments the layout needs fails with the limit
    // error, whichever piece of the box it stops at.
    let (whole, _, _) = boxes_and_paragraphs_in_columns(&[
        ("height:120px;background:green", 0),
        ("background:green", 1),
    ]);
    let needed = whole.fragment_tree.fragments.len();
    for limit in 1..needed {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
        let container = doc.append_element(
            Some(body),
            "div",
            Some(
                "display:block;width:300px;height:50px;columns:3;column-gap:0;\
                 column-fill:auto;orphans:1;widows:1",
            ),
        );
        doc.append_element(
            Some(container),
            "div",
            Some("display:block;height:120px;background:green"),
        );
        let paragraph = doc.append_element(
            Some(container),
            "div",
            Some("display:block;background:green"),
        );
        doc.append_text(paragraph, "x");
        doc.set_font_collection(crate::layout::test_support::ifc_ahem_fonts());
        doc.fragment_tree.limit = limit;
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        let mut page = PageBox::new();
        page.width = 400.0;
        page.height = 300.0;
        let result = layout_single_page(&mut doc, &cascade, page);
        assert!(
            matches!(result, Err(LayoutError::FragmentLimitExceeded { .. })),
            "{limit}: {result:?}"
        );
    }
}

#[test]
fn a_balanced_sized_box_breaks_across_the_balanced_columns() {
    // A browser balances the 60px box and the two lines into columns of
    // about 26.67px; the box fills two of them and the lines follow its
    // last piece.
    let (doc, _, children) = boxes_and_paragraphs_in_container(
        "column-fill:balance",
        &[("height:60px;background:green", 0), ("background:green", 2)],
    );
    let places = fragment_places(&doc, children[0]);
    let columns: Vec<usize> = places.iter().map(|place| place.0).collect();
    assert_eq!(columns, [0, 1, 2]);
    assert!((places[0].2 - 80.0 / 3.0).abs() < 0.01, "{places:?}");
    assert!((places[2].2 - 20.0 / 3.0).abs() < 0.01, "{places:?}");
    let (ranges, boxes) = paragraph_pieces(&doc, children[1]);
    assert_eq!(ranges, [(0, 2, 2)]);
    assert!((boxes[0].0 - places[2].2).abs() < 0.01, "{boxes:?}");
}

#[test]
fn a_balanced_sized_box_leaves_no_sliver_in_a_full_column() {
    // Balancing leaves a fraction of a pixel under the lines in the second
    // column. A browser starts the box in the third column instead.
    let (doc, _, children) = boxes_and_paragraphs_in_container(
        "column-fill:balance",
        &[("background:green", 4), ("height:20px;background:green", 0)],
    );
    assert_eq!(fragment_places(&doc, children[1]), [(2, 0.0, 20.0)]);
}

/// A one-column container 300px wide holding a 100x20 left float, then a
/// block with `block_css`, then `rest` more children. Returns the fragments
/// (x, y) of each child after the container.
fn float_then_blocks(block_css: &str, rest: &[&str]) -> Vec<(f32, f32)> {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
    let article = doc.append_element(
        Some(body),
        "article",
        Some("display:block;columns:1;width:300px"),
    );
    doc.append_element(
        Some(article),
        "div",
        Some("display:block;float:left;width:100px;height:20px"),
    );
    let mut ids = vec![doc.append_element(
        Some(article),
        "div",
        Some(format!("display:block;{block_css}").as_str()),
    )];
    for css in rest {
        ids.push(doc.append_element(
            Some(article),
            "div",
            Some(format!("display:block;{css}").as_str()),
        ));
    }
    lay_out_in_ahem(&mut doc, 400.0, 300.0);
    ids.iter()
        .map(|&id| {
            let fragment = doc
                .fragment_tree
                .fragments
                .iter()
                .find(|fragment| fragment.node_id == id)
                .expect("a fragment of the child");
            (fragment.rect.x, fragment.rect.y)
        })
        .collect()
}

#[test]
fn a_block_after_a_float_in_a_column_starts_at_the_top_of_the_float() {
    // Floats take no room in the flow, so the block after one starts where
    // it does, as in Chromium, whether it has a height or not.
    assert_eq!(float_then_blocks("height:0", &[]), [(0.0, 0.0)]);
    // A float after the block sits beside the first float, below the block.
    assert_eq!(
        float_then_blocks("height:10px", &["float:left;width:100px;height:20px"]),
        [(0.0, 0.0), (100.0, 10.0)]
    );
}

#[test]
fn widows_that_cloned_edges_leave_no_room_for_yield() {
    // Each piece holds 6px of padding above and below its lines, so a 50px
    // column takes three 10px lines. A paragraph with edges keeps the lines
    // that fit an empty column, so the widows yield.
    let (doc, _, paragraph) =
        padded_paragraph_columns("padding:6px 0;box-decoration-break:clone;widows:4", 9);
    let (ranges, _) = paragraph_pieces(&doc, paragraph);
    assert_eq!(ranges, [(0, 3, 0), (3, 6, 1), (6, 9, 2)]);
}

#[test]
fn a_positioned_box_with_more_column_pieces_than_the_budget_fails_the_layout() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::{LayoutError, PageBox};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;margin:0;font:10px/10px sans-serif"),
    );
    let mc = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:60px;height:40px;column-count:2;column-gap:0;column-fill:auto"),
    );
    let paragraph = doc.append_element(Some(mc), "div", Some("display:block"));
    doc.append_text(paragraph, "x x x x ");
    let inline = doc.append_element(
        Some(paragraph),
        "span",
        Some("display:inline;position:relative"),
    );
    doc.append_text(inline, "y");
    // Each 40px column holds one piece of the box, so it needs more pieces
    // than the cap of records allows.
    doc.append_element(
        Some(inline),
        "span",
        Some("display:block;position:absolute;left:0;top:0;width:30px;height:4000000px"),
    );
    doc.append_text(paragraph, " x x x x x x x x");
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    let limit = doc.fragment_tree.limit;
    assert!(matches!(
        layout_single_page(&mut doc, &cascade, page),
        Err(LayoutError::FragmentLimitExceeded { limit: reported }) if reported == limit
    ));
}

#[test]
fn a_box_cut_below_a_float_stops_layout_when_its_pieces_reach_the_fragment_limit() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let build = |limit: Option<usize>| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0"));
        let container = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:300px;height:50px;columns:3;column-gap:0;column-fill:auto"),
        );
        doc.append_element(
            Some(container),
            "div",
            Some("display:block;float:left;width:20px;height:10px"),
        );
        doc.append_element(
            Some(container),
            "div",
            Some("display:block;clear:both;height:400px;background:green"),
        );
        if let Some(limit) = limit {
            doc.fragment_tree.limit = limit;
        }
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        let mut page = PageBox::new();
        page.width = 400.0;
        page.height = 300.0;
        let result = layout_single_page(&mut doc, &cascade, page).map(|_| ());
        (doc, result)
    };
    let (whole, result) = build(None);
    assert!(result.is_ok(), "{result:?}");
    let needed = whole.fragment_tree.fragments.len();
    // The box's pieces are among the last fragments the layout records.
    let result = build(Some(needed - 1)).1;
    assert!(
        matches!(result, Err(LayoutError::FragmentLimitExceeded { .. })),
        "{result:?}"
    );
}

#[test]
fn the_height_a_positioned_box_needs_counts_the_columns_it_has_left() {
    use super::column_line_boxes::out_of_flow_need;
    // A box that breaks shares the columns from where it starts.
    assert_eq!(out_of_flow_need(10.0, 0, 80.0, false, 30.0, 2), 45.0);
    // One that starts past the end of its column starts the next one.
    assert_eq!(out_of_flow_need(40.0, 0, 20.0, false, 30.0, 3), 15.0);
    // A monolithic box stays whole in the column it starts in.
    assert_eq!(out_of_flow_need(40.0, 0, 20.0, true, 30.0, 3), 30.0);
    // A box past the last column, or with no place, needs nothing.
    assert_eq!(out_of_flow_need(70.0, 0, 20.0, false, 30.0, 2), 0.0);
    assert_eq!(out_of_flow_need(-5.0, 0, 20.0, false, 30.0, 2), 0.0);
    assert_eq!(out_of_flow_need(f32::NAN, 0, 20.0, false, 30.0, 2), 0.0);
    // A single column, or columns with no height yet, hold the box where it
    // starts.
    assert_eq!(out_of_flow_need(40.0, 0, 20.0, false, 30.0, 1), 60.0);
    assert_eq!(out_of_flow_need(40.0, 0, 20.0, false, 0.0, 2), 30.0);
}

#[test]
fn the_last_step_of_the_growth_takes_what_a_positioned_box_needs() {
    use super::{OUT_OF_FLOW_STEPS, out_of_flow_step};
    let last = OUT_OF_FLOW_STEPS - 1;
    assert_eq!(out_of_flow_step(0, None, 40.0, 35.0), 35.0);
    assert_eq!(out_of_flow_step(0, Some(30.0), 40.0, 35.0), 30.0);
    assert_eq!(out_of_flow_step(last, None, 40.0, 35.0), 40.0);
    // The last step holds every box, not only the one that needs least.
    assert_eq!(out_of_flow_step(last, Some(80.0), 40.0, 35.0), 80.0);
}

/// A container of `container_css` holding a wrapper of `wrapper_css` around a
/// paragraph of `lines` lines, and after it a paragraph of `after` lines, in
/// 10px Ahem lines, with `orphans` and `widows` at 1. Returns the document,
/// the wrapper, the paragraph in it and the paragraph after it.
fn sized_wrapper_columns(
    container_css: &str,
    wrapper_css: &str,
    paragraph_css: &str,
    lines: usize,
    after: usize,
) -> (Document, usize, usize, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("margin:0;font:10px/10px Ahem;orphans:1;widows:1"),
    );
    let container = doc.append_element(Some(body), "div", Some(container_css));
    let wrapper = doc.append_element(Some(container), "div", Some(wrapper_css));
    let paragraph = doc.append_element(Some(wrapper), "div", Some(paragraph_css));
    let next = doc.append_element(Some(container), "div", Some("display:block"));
    for (parent, count) in [(paragraph, lines), (next, after)] {
        for line in 0..count {
            doc.append_text(parent, "x");
            if line + 1 < count {
                doc.append_element(Some(parent), "br", None::<&str>);
            }
        }
    }
    lay_out_in_ahem(&mut doc, 800.0, 600.0);
    (doc, wrapper, paragraph, next)
}

const TWO_FILLED_COLUMNS: &str =
    "display:block;width:200px;height:100px;columns:2;column-gap:0;column-fill:auto";

/// The column of each piece of the paragraph `paragraph`, with whether the
/// piece sits in the piece of `wrapper` in that same column.
fn paragraph_piece_homes(doc: &Document, paragraph: usize, wrapper: usize) -> Vec<(usize, bool)> {
    let fragments = &doc.fragment_tree.fragments;
    fragments
        .iter()
        .filter(|fragment| fragment.node_id == paragraph)
        .map(|fragment| {
            let home = fragment.parent.map(|parent| &fragments[parent]);
            (
                fragment.fragmentainer,
                home.is_some_and(|home| {
                    home.node_id == wrapper && home.fragmentainer == fragment.fragmentainer
                }),
            )
        })
        .collect()
}

#[test]
fn a_wrapper_with_a_height_breaks_between_columns_of_their_width() {
    // Chromium: the 150px wrapper fills the first 100px column and takes
    // 50px of the second; its 12 lines break after the tenth. Both pieces
    // are a column wide, not the width of the container.
    let (doc, wrapper, paragraph, _) = sized_wrapper_columns(
        TWO_FILLED_COLUMNS,
        "display:block;height:150px;background:red",
        "display:block",
        12,
        0,
    );
    assert_eq!(
        fragment_rects(&doc, wrapper),
        [(0, 0.0, 0.0, 100.0), (1, 100.0, 0.0, 50.0)]
    );
    assert_eq!(
        paragraph_pieces(&doc, paragraph).0,
        [(0, 10, 0), (10, 12, 1)]
    );
    // The lines in the second column sit in the wrapper's piece there, which
    // paints its background before them.
    assert_eq!(
        paragraph_piece_homes(&doc, paragraph, wrapper),
        [(0, true), (1, true)]
    );
}

#[test]
fn the_room_below_the_boxes_of_a_wrapper_with_a_height_is_cut_at_column_ends() {
    // Chromium: three lines stay in the first column, and the rest of the
    // 150px goes on into the second; none of the lines moves with it, as
    // they would with padding there.
    for wrapper_css in ["height:150px", "min-height:150px"] {
        let (doc, wrapper, paragraph, _) = sized_wrapper_columns(
            TWO_FILLED_COLUMNS,
            &format!("display:block;{wrapper_css};background:red"),
            "display:block",
            3,
            0,
        );
        assert_eq!(
            fragment_rects(&doc, wrapper),
            [(0, 0.0, 0.0, 100.0), (1, 100.0, 0.0, 50.0)],
            "{wrapper_css}"
        );
        assert_eq!(
            paragraph_pieces(&doc, paragraph).0,
            [(0, 3, 0)],
            "{wrapper_css}"
        );
    }
}

#[test]
fn a_line_pushed_past_a_column_end_takes_room_from_the_wrapper_height() {
    // Chromium: in 95px columns the tenth line goes to the second column,
    // and the 5px it leaves is part of the 150px: the wrapper takes 95px and
    // then 55px, not 60px.
    let (doc, wrapper, paragraph, _) = sized_wrapper_columns(
        "display:block;width:200px;height:95px;columns:2;column-gap:0;column-fill:auto",
        "display:block;height:150px;background:red",
        "display:block",
        12,
        0,
    );
    assert_eq!(
        fragment_rects(&doc, wrapper),
        [(0, 0.0, 0.0, 95.0), (1, 100.0, 0.0, 55.0)]
    );
    assert_eq!(paragraph_pieces(&doc, paragraph).0, [(0, 9, 0), (9, 12, 1)]);
}

#[test]
fn balanced_columns_share_the_height_of_a_wrapper_between_its_lines() {
    // Chromium: the columns balance at 75px, half the wrapper, and the eighth
    // line, which the column end would cut, starts the second column.
    let (doc, wrapper, paragraph, _) = sized_wrapper_columns(
        "display:block;width:200px;height:100px;columns:2;column-gap:0",
        "display:block;height:150px;background:red",
        "display:block",
        12,
        0,
    );
    assert_eq!(
        fragment_rects(&doc, wrapper),
        [(0, 0.0, 0.0, 75.0), (1, 100.0, 0.0, 75.0)]
    );
    assert_eq!(paragraph_pieces(&doc, paragraph).0, [(0, 7, 0), (7, 12, 1)]);
}

#[test]
fn a_paragraph_after_a_wrapper_with_a_height_starts_where_the_height_ends() {
    // Chromium: the 60px wrapper stays in the first column, and the next
    // paragraph follows it there, 4 lines before the column ends.
    let (doc, wrapper, paragraph, next) = sized_wrapper_columns(
        TWO_FILLED_COLUMNS,
        "display:block;height:60px;background:red",
        "display:block",
        3,
        12,
    );
    assert_eq!(fragment_rects(&doc, wrapper), [(0, 0.0, 0.0, 60.0)]);
    assert_eq!(paragraph_pieces(&doc, paragraph).0, [(0, 3, 0)]);
    assert_eq!(paragraph_pieces(&doc, next).0, [(0, 4, 0), (4, 12, 1)]);
}

#[test]
fn the_height_of_a_wrapper_counts_from_the_margin_its_first_box_collapses_through() {
    // Chromium: the 20px top margin of the paragraph collapses through the
    // wrapper's, which has no padding or border above it, so the wrapper
    // starts 20px down and its 150px end 70px down the second column.
    let (doc, wrapper, paragraph, _) = sized_wrapper_columns(
        TWO_FILLED_COLUMNS,
        "display:block;height:150px;background:red",
        "display:block;margin-top:20px",
        3,
        0,
    );
    assert_eq!(
        fragment_rects(&doc, wrapper),
        [(0, 0.0, 20.0, 80.0), (1, 100.0, 0.0, 70.0)]
    );
    assert_eq!(paragraph_pieces(&doc, paragraph).0, [(0, 3, 0)]);
}

#[test]
fn lines_in_a_later_column_of_a_painted_wrapper_sit_in_its_piece_there() {
    // A wrapper whose padding below goes on into the second column paints a
    // piece there; the two lines the column holds sit in that piece, so they
    // are painted over its background, not under it (Chromium shows them).
    let (doc, wrapper, paragraph, _) = sized_wrapper_columns(
        TWO_FILLED_COLUMNS,
        "display:block;padding-bottom:30px;background:red",
        "display:block",
        12,
        0,
    );
    assert_eq!(
        paragraph_pieces(&doc, paragraph).0,
        [(0, 10, 0), (10, 12, 1)]
    );
    assert_eq!(
        paragraph_piece_homes(&doc, paragraph, wrapper),
        [(0, true), (1, true)]
    );
}

#[test]
fn a_wrapper_inside_a_painted_one_has_a_piece_in_each_column_of_the_outer() {
    // The inner wrapper paints nothing, but its lines in the second column
    // sit in its piece there, which sits in the outer wrapper's piece there,
    // so the outer background is painted before them (Chromium shows them).
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("margin:0;font:10px/10px Ahem;orphans:1;widows:1"),
    );
    let container = doc.append_element(Some(body), "div", Some(TWO_FILLED_COLUMNS));
    let outer = doc.append_element(
        Some(container),
        "div",
        Some("display:block;height:150px;background:red"),
    );
    let inner = doc.append_element(Some(outer), "div", Some("display:block"));
    let paragraph = doc.append_element(Some(inner), "div", Some("display:block"));
    for line in 0..12 {
        doc.append_text(paragraph, "x");
        if line < 11 {
            doc.append_element(Some(paragraph), "br", None::<&str>);
        }
    }
    lay_out_in_ahem(&mut doc, 800.0, 600.0);
    assert_eq!(
        fragment_rects(&doc, outer),
        [(0, 0.0, 0.0, 100.0), (1, 100.0, 0.0, 50.0)]
    );
    assert_eq!(
        paragraph_pieces(&doc, paragraph).0,
        [(0, 10, 0), (10, 12, 1)]
    );
    assert_eq!(
        paragraph_piece_homes(&doc, paragraph, inner),
        [(0, true), (1, true)]
    );
    assert_eq!(
        paragraph_piece_homes(&doc, inner, outer),
        [(0, true), (1, true)]
    );
}

#[test]
fn a_wrapper_whose_minimum_or_maximum_does_not_bind_collapses_margins_through_its_end() {
    // Chromium: the wrapper is as tall as its three lines, and the 10px
    // margin below the paragraph collapses through its end with its own
    // margin, so the next paragraph starts 10px or 20px below it.
    for (wrapper_css, next_y) in [
        ("min-height:20px", 40.0),
        ("max-height:500px;margin-bottom:20px", 50.0),
    ] {
        let (doc, wrapper, _, next) = sized_wrapper_columns(
            TWO_FILLED_COLUMNS,
            &format!("display:block;{wrapper_css};background:red"),
            "display:block;margin-bottom:10px",
            3,
            3,
        );
        assert_eq!(
            fragment_rects(&doc, wrapper),
            [(0, 0.0, 0.0, 30.0)],
            "{wrapper_css}"
        );
        assert_eq!(
            fragment_rects(&doc, next),
            [(0, 0.0, next_y, 30.0)],
            "{wrapper_css}"
        );
    }
}

#[test]
fn the_height_of_a_wrapper_that_starts_a_formatting_context_holds_the_margin_of_its_first_box() {
    // Chromium: the 20px top margin of the paragraph stays inside the
    // flow-root wrapper, which starts at the column top and ends its 150px
    // 50px down the second column.
    let (doc, wrapper, paragraph, next) = sized_wrapper_columns(
        TWO_FILLED_COLUMNS,
        "display:flow-root;height:150px;background:red",
        "display:block;margin-top:20px",
        6,
        1,
    );
    assert_eq!(
        fragment_rects(&doc, wrapper),
        [(0, 0.0, 0.0, 100.0), (1, 100.0, 0.0, 50.0)]
    );
    assert_eq!(paragraph_pieces(&doc, paragraph).0, [(0, 6, 0)]);
    assert_eq!(paragraph_pieces(&doc, next).0, [(0, 1, 1)]);
}

#[test]
fn a_percentage_height_of_a_wrapper_in_one_with_an_auto_height_follows_its_boxes() {
    // Chromium: 50% of the outer wrapper's auto height computes to auto, so
    // the inner wrapper is as tall as its 12 lines, 20px into the second
    // column.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("margin:0;font:10px/10px Ahem;orphans:1;widows:1"),
    );
    let container = doc.append_element(Some(body), "div", Some(TWO_FILLED_COLUMNS));
    let outer = doc.append_element(Some(container), "div", Some("display:block"));
    let inner = doc.append_element(
        Some(outer),
        "div",
        Some("display:block;height:50%;background:red"),
    );
    let paragraph = doc.append_element(Some(inner), "div", Some("display:block"));
    for line in 0..12 {
        doc.append_text(paragraph, "x");
        if line < 11 {
            doc.append_element(Some(paragraph), "br", None::<&str>);
        }
    }
    lay_out_in_ahem(&mut doc, 800.0, 600.0);
    assert_eq!(
        fragment_rects(&doc, inner),
        [(0, 0.0, 0.0, 100.0), (1, 100.0, 0.0, 20.0)]
    );
    assert_eq!(
        paragraph_pieces(&doc, paragraph).0,
        [(0, 10, 0), (10, 12, 1)]
    );
}

#[test]
fn a_percentage_height_of_a_percentage_of_a_definite_height_holds_the_last_bottom_margin() {
    // Chromium: 25% of the outer wrapper's 200% of the 100px container is a
    // 50px height of its own, which the 50px paragraph fills, so its 10px
    // bottom margin stays inside the wrapper and the next paragraph starts
    // 50px down: 5 of its 14 lines fit the first column.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("margin:0;font:10px/10px Ahem;orphans:1;widows:1"),
    );
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:200px;height:100px;columns:2;column-gap:0;column-fill:auto"),
    );
    let outer = doc.append_element(Some(container), "div", Some("display:block;height:200%"));
    let inner = doc.append_element(Some(outer), "div", Some("display:block;height:25%"));
    let paragraph =
        doc.append_element(Some(inner), "div", Some("display:block;margin-bottom:10px"));
    for line in 0..5 {
        doc.append_text(paragraph, "x");
        if line < 4 {
            doc.append_element(Some(paragraph), "br", None::<&str>);
        }
    }
    let next = doc.append_element(Some(outer), "div", Some("display:block"));
    for line in 0..14 {
        doc.append_text(next, "y");
        if line < 13 {
            doc.append_element(Some(next), "br", None::<&str>);
        }
    }
    lay_out_in_ahem(&mut doc, 800.0, 600.0);
    assert_eq!(paragraph_pieces(&doc, next).0, [(0, 5, 0), (5, 14, 1)]);
}

#[test]
fn a_wrapper_with_only_a_maximum_height_that_does_not_bind_breaks_between_columns() {
    // Chromium: the 200px maximum leaves the wrapper as tall as its 12 lines,
    // which break after 10 of them into the second column.
    let (doc, wrapper, paragraph, _) = sized_wrapper_columns(
        TWO_FILLED_COLUMNS,
        "display:block;max-height:200px;background:red",
        "display:block",
        12,
        0,
    );
    assert_eq!(
        fragment_rects(&doc, wrapper),
        [(0, 0.0, 0.0, 100.0), (1, 100.0, 0.0, 20.0)]
    );
    assert_eq!(
        paragraph_pieces(&doc, paragraph).0,
        [(0, 10, 0), (10, 12, 1)]
    );
}

/// The pieces that layout broke `node` into, as the column, the offset and
/// the size of each, relative to the box.
fn pieces_of(doc: &Document, node: usize) -> Vec<(usize, f32, f32, f32, f32)> {
    doc.layout_fragments()
        .iter()
        .filter(|fragment| fragment.node_id == node)
        .map(|fragment| {
            (
                fragment.fragmentainer,
                fragment.rect.x,
                fragment.rect.y,
                fragment.rect.width,
                fragment.rect.height,
            )
        })
        .collect()
}

#[test]
fn a_column_end_cuts_an_empty_block_among_the_lines_of_a_paragraph() {
    // Two lines leave 20px of the first 60px column to a 40px block: the
    // column end cuts it, and the rest of it, and the line after it, go on at
    // the top of the second column. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "height:60px;column-fill:auto",
        &[
            Part::Lines(2),
            Part::Box("display:block;height:40px"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, 40.0, 40.0, 40.0));
    assert_eq!(
        pieces_of(&doc, boxes[0]),
        [(0, 0.0, 0.0, 40.0, 20.0), (1, 60.0, -40.0, 40.0, 20.0)]
    );
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 2, 0, 0.0, 0.0), (2, 3, 1, 60.0, 20.0)]
    );
    // Nothing but the piece of the block reaches the second column without
    // the line, and the rules run beside it.
    let (mut doc, container, boxes) = column_container(
        "height:60px;column-fill:auto",
        &[Part::Lines(2), Part::Box("display:block;height:40px")],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(pieces_of(&doc, boxes[0]).len(), 2);
    let occupied: Vec<_> = doc.nodes.column_results(container).multicol_groups[0]
        .occupied
        .iter()
        .copied()
        .collect();
    assert_eq!(occupied, [0, 1]);
    assert_eq!(doc.nodes[container].layout.size.height, 60.0);
}

#[test]
fn balanced_columns_share_an_empty_block_that_a_column_end_cuts() {
    // 120px of content balance at 60px in two columns. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Lines(2),
            Part::Box("display:block;height:40px"),
            Part::Lines(2),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        pieces_of(&doc, boxes[0]),
        [(0, 0.0, 0.0, 40.0, 20.0), (1, 60.0, -40.0, 40.0, 20.0)]
    );
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 2, 0, 0.0, 0.0), (2, 4, 1, 60.0, 20.0)]
    );
    assert_eq!(doc.nodes[container].layout.size.height, 60.0);
}

#[test]
fn balanced_columns_round_an_uneven_share_up_to_a_sixty_fourth() {
    // 100px of content in three columns: Chromium balances them at 33.34375px,
    // 100/3 rounded up to its 1/64 px grid, and cuts each block there.
    let (mut doc, container, boxes) = column_container(
        "width:160px;column-count:3",
        &[
            Part::Lines(1),
            Part::Box("display:block;height:20px"),
            Part::Lines(1),
            Part::Box("display:block;height:20px"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 240.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 33.34375);
    assert_eq!(
        pieces_of(&doc, boxes[0]),
        [
            (0, 0.0, 0.0, 40.0, 13.34375),
            (1, 60.0, -20.0, 40.0, 6.65625)
        ]
    );
    assert_eq!(
        pieces_of(&doc, boxes[1]),
        [
            (1, 0.0, 0.0, 40.0, 6.6875),
            (2, 60.0, -26.65625, 40.0, 13.3125)
        ]
    );
    assert_eq!(
        column_ranges(&doc, container),
        [
            (0, 1, 0, 0.0, 0.0),
            (1, 2, 1, 60.0, 6.65625),
            (2, 3, 2, 120.0, 13.3125)
        ]
    );
}

#[test]
fn an_empty_block_taller_than_a_column_goes_on_over_several() {
    // A 100px block after a line takes the rest of the first 40px column, all
    // of the second, and a third past the last; the line after it starts a
    // fourth. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "height:40px;column-fill:auto",
        &[
            Part::Lines(1),
            Part::Box("display:block;height:100px"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 300.0, 160.0);
    assert_eq!(
        pieces_of(&doc, boxes[0]),
        [
            (0, 0.0, 0.0, 40.0, 20.0),
            (1, 60.0, -20.0, 40.0, 40.0),
            (2, 120.0, -20.0, 40.0, 40.0)
        ]
    );
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 1, 0, 0.0, 0.0), (1, 2, 3, 180.0, 0.0)]
    );
}

#[test]
fn a_cut_block_keeps_its_bottom_margin_and_slices_its_border() {
    // The margin below the second piece pushes the line down 10px. Values
    // match Chromium.
    let (mut doc, container, boxes) = column_container(
        "height:60px;column-fill:auto",
        &[
            Part::Lines(2),
            Part::Box("display:block;height:40px;margin-bottom:10px"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 2, 0, 0.0, 0.0), (2, 3, 1, 60.0, 30.0)]
    );
    assert_eq!(pieces_of(&doc, boxes[0]).len(), 2);
    // A bordered block paints whole in each piece, moved up by what the
    // pieces before it took, and its column cuts it: 20px of its 40px border
    // box in each column, as in Chromium.
    let (mut doc, container, boxes) = column_container(
        "height:60px;column-fill:auto",
        &[
            Part::Lines(2),
            Part::Box("display:block;height:20px;border:10px solid red"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        pieces_of(&doc, boxes[0]),
        [(0, 0.0, 0.0, 40.0, 40.0), (1, 60.0, -60.0, 40.0, 40.0)]
    );
    let clips: Vec<_> = doc
        .layout_fragments()
        .iter()
        .filter(|fragment| fragment.node_id == boxes[0])
        .map(|fragment| {
            fragment
                .fragmentainer_clip
                .map(|clip| (clip.rect.y, clip.rect.height))
        })
        .collect();
    assert_eq!(clips, [Some((0.0, 20.0)), Some((-40.0, 20.0))]);
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 2, 0, 0.0, 0.0), (2, 3, 1, 60.0, 20.0)]
    );
}

#[test]
fn a_block_that_avoids_breaks_inside_moves_whole() {
    // Values match Chromium.
    let (mut doc, _, boxes) = column_container(
        "height:60px;column-fill:auto",
        &[
            Part::Lines(2),
            Part::Box("display:block;height:40px;break-inside:avoid"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert!(pieces_of(&doc, boxes[0]).is_empty());
    assert_eq!(box_rect(&doc, boxes[0]), (60.0, 0.0, 40.0, 40.0));
}

#[test]
fn a_cut_block_that_starts_the_columns_keeps_its_top_margin_in_the_first() {
    // The 10px margin stays above the block in the first column, which then
    // holds 50px of it. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "height:60px;column-fill:auto",
        &[
            Part::Box("display:block;height:100px;margin-top:10px"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 300.0, 160.0);
    assert_eq!(box_rect(&doc, boxes[0]), (0.0, 10.0, 40.0, 100.0));
    assert_eq!(
        pieces_of(&doc, boxes[0]),
        [(0, 0.0, 0.0, 40.0, 50.0), (1, 60.0, -10.0, 40.0, 50.0)]
    );
    assert_eq!(column_ranges(&doc, container), [(0, 1, 2, 120.0, 0.0)]);

    let (mut doc, container, boxes) = column_container(
        "height:60px;column-fill:auto",
        &[
            Part::Box("display:block;height:80px;margin-top:10px;border:5px solid red"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 300.0, 160.0);
    assert_eq!(
        pieces_of(&doc, boxes[0]),
        [(0, 0.0, 0.0, 40.0, 90.0), (1, 60.0, -60.0, 40.0, 90.0)]
    );
    assert_eq!(column_ranges(&doc, container), [(0, 1, 1, 60.0, 40.0)]);
}

#[test]
fn balanced_columns_that_end_in_a_cut_settle_on_the_least_height() {
    // A 100px empty block, a 60px block that avoids breaks and a line need
    // 80px columns: the first ends in a cut. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "width:160px;column-count:3",
        &[
            Part::Box("display:block;height:100px"),
            Part::Box("display:block;height:60px;break-inside:avoid"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 240.0, 260.0);
    assert_eq!(doc.nodes[container].layout.size.height, 80.0);
    assert_eq!(
        pieces_of(&doc, boxes[0]),
        [(0, 0.0, 0.0, 40.0, 80.0), (1, 60.0, 0.0, 40.0, 20.0)]
    );
    assert_eq!(box_rect(&doc, boxes[1]), (60.0, 20.0, 40.0, 60.0));
    assert_eq!(column_ranges(&doc, container), [(0, 1, 2, 120.0, 0.0)]);
}

/// Append `count` lines to `node`, each one `letter`.
fn append_lines(doc: &mut Document, node: usize, count: usize, letter: &str) {
    for line in 0..count {
        doc.append_text(node, letter);
        if line + 1 < count {
            doc.append_element(Some(node), "br", None::<&str>);
        }
    }
}

/// A column container whose own lines are `before` lines, a block of
/// `block_css` holding `inner` lines, a span with one line, and, when
/// `line_after`, one more line, laid out. The document, the container and
/// the block.
fn lines_around_a_block(
    container_css: &str,
    before: usize,
    block_css: &str,
    inner: usize,
    line_after: bool,
) -> (Document, usize, usize) {
    let (mut doc, container, boxes) =
        column_container(container_css, &[Part::Lines(before), Part::Box(block_css)]);
    append_lines(&mut doc, boxes[0], inner, "y");
    let tail = doc.append_element(Some(container), "span", None::<&str>);
    doc.append_text(tail, "x");
    if line_after {
        doc.append_element(Some(container), "br", None::<&str>);
        doc.append_text(container, "x");
    }
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    (doc, container, boxes[0])
}

/// The line ranges of the block `node` in its columns, as
/// `(first line, end, column, x, y)`, relative to the block.
fn block_ranges(doc: &Document, node: usize) -> Vec<(usize, usize, usize, f32, f32)> {
    let ranges = column_ranges(doc, node);
    assert!(
        doc.nodes[node]
            .ifc
            .as_ref()
            .is_some_and(|root| root.multicol_fragment_origins_recorded),
        "each piece of the block is the origin of the lines it holds"
    );
    ranges
}

#[test]
fn a_column_end_breaks_between_the_lines_of_a_block_among_lines() {
    // Two lines leave 20px of the first 60px column to a block of three
    // lines: its first line ends the column and the other two, with the line
    // after the block, go on at the top of the second. Values match Chromium,
    // with or without a background on the block, and for a flow root too.
    for block_css in [
        "display:block",
        "display:block;background:red",
        "display:flow-root",
        "display:flow-root;background:red",
    ] {
        let (doc, container, block) =
            lines_around_a_block("height:60px;column-fill:auto", 2, block_css, 3, false);
        assert_eq!(box_rect(&doc, block), (0.0, 40.0, 40.0, 60.0));
        assert_eq!(
            pieces_of(&doc, block),
            [(0, 0.0, 0.0, 40.0, 20.0), (1, 60.0, -40.0, 40.0, 40.0)]
        );
        assert_eq!(
            block_ranges(&doc, block),
            [(0, 1, 0, 0.0, 0.0), (1, 3, 1, 60.0, -40.0)]
        );
        assert_eq!(
            column_ranges(&doc, container),
            [(0, 2, 0, 0.0, 0.0), (2, 3, 1, 60.0, 40.0)]
        );
    }
}

#[test]
fn the_balance_breaks_between_the_lines_of_a_block_among_lines() {
    // Six lines in all, two of them in the block, balance to three in each
    // column: the block's second line starts the second column. Values
    // match Chromium.
    let (doc, container, block) = lines_around_a_block("", 2, "display:block", 2, true);
    assert_eq!(doc.nodes[container].layout.size.height, 60.0);
    assert_eq!(
        pieces_of(&doc, block),
        [(0, 0.0, 0.0, 40.0, 20.0), (1, 60.0, -40.0, 40.0, 20.0)]
    );
    assert_eq!(
        block_ranges(&doc, block),
        [(0, 1, 0, 0.0, 0.0), (1, 2, 1, 60.0, -40.0)]
    );
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 2, 0, 0.0, 0.0), (2, 4, 1, 60.0, 20.0)]
    );
    // Eight lines, four of them in the block, balance to four in each, in a
    // flow root with a background too.
    for block_css in ["display:block", "display:flow-root;background:red"] {
        let (doc, container, block) = lines_around_a_block("", 2, block_css, 4, true);
        assert_eq!(doc.nodes[container].layout.size.height, 80.0, "{block_css}");
        assert_eq!(
            pieces_of(&doc, block),
            [(0, 0.0, 0.0, 40.0, 40.0), (1, 60.0, -40.0, 40.0, 40.0)],
            "{block_css}"
        );
        assert_eq!(
            block_ranges(&doc, block),
            [(0, 2, 0, 0.0, 0.0), (2, 4, 1, 60.0, -40.0)],
            "{block_css}"
        );
    }
}

#[test]
fn the_orphans_and_widows_of_a_block_among_lines_keep_its_own_lines() {
    // The container keeps one line on each side of a break, the block two:
    // of its four lines, the first column takes two after the line before it,
    // and the other two go on. Values match Chromium.
    let (doc, container, block) = lines_around_a_block(
        "height:60px;column-fill:auto",
        1,
        "display:block;orphans:2;widows:2",
        4,
        false,
    );
    assert_eq!(box_rect(&doc, block), (0.0, 20.0, 40.0, 80.0));
    assert_eq!(
        pieces_of(&doc, block),
        [(0, 0.0, 0.0, 40.0, 40.0), (1, 60.0, -20.0, 40.0, 40.0)]
    );
    assert_eq!(
        block_ranges(&doc, block),
        [(0, 2, 0, 0.0, 0.0), (2, 4, 1, 60.0, -20.0)]
    );
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 1, 0, 0.0, 0.0), (1, 2, 1, 60.0, 40.0)]
    );
}

#[test]
fn a_block_among_lines_with_margins_goes_on_whole() {
    // The margin before the block takes what the first column had left for
    // its first line, so the block goes on whole in the second column and the
    // line after it in the third. Values match Chromium.
    let (doc, container, block) = lines_around_a_block(
        "height:60px;column-fill:auto",
        2,
        "display:block;margin-top:10px;margin-bottom:10px",
        3,
        false,
    );
    assert_eq!(box_rect(&doc, block), (60.0, 0.0, 40.0, 60.0));
    assert!(pieces_of(&doc, block).is_empty());
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 2, 0, 0.0, 0.0), (2, 3, 2, 120.0, 0.0)]
    );
}

#[test]
fn a_measure_of_the_columns_breaks_between_the_lines_of_a_block_among_lines() {
    // A flex line and a grid row measure the container before they lay it
    // out, and the measure breaks between the block's lines as the layout
    // does: the columns are 60px tall either way, also for a block that
    // lays out its content on its own. Values match Chromium.
    for (wrapper, block_css) in [
        ("display:flex", "display:block"),
        ("display:flex;align-items:flex-start", "display:block"),
        ("display:grid", "display:block"),
        ("display:flex", "display:block;contain:layout"),
        ("display:flex", "display:block;align-content:center"),
        ("display:flex", "display:flow-root"),
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0;font:20px/20px Ahem"));
        let outer = doc.append_element(Some(body), "div", Some(wrapper));
        let container = doc.append_element(
            Some(outer),
            "div",
            Some("display:block;width:100px;column-count:2;column-gap:20px;orphans:1;widows:1"),
        );
        append_lines(&mut doc, container, 2, "x");
        let block = doc.append_element(Some(container), "div", Some(block_css));
        append_lines(&mut doc, block, 2, "y");
        let tail = doc.append_element(Some(container), "span", None::<&str>);
        doc.append_text(tail, "x");
        doc.append_element(Some(container), "br", None::<&str>);
        doc.append_text(container, "x");
        lay_out_in_ahem(&mut doc, 180.0, 160.0);
        assert_eq!(
            doc.nodes[container].layout.size.height, 60.0,
            "{wrapper} / {block_css}"
        );
        assert_eq!(
            doc.nodes[outer].layout.size.height, 60.0,
            "{wrapper} / {block_css}"
        );
        assert_eq!(
            pieces_of(&doc, block),
            [(0, 0.0, 0.0, 40.0, 20.0), (1, 60.0, -40.0, 40.0, 20.0)],
            "{wrapper} / {block_css}"
        );
    }
}

/// The pieces of the block `node` as `(column, x, y, width, height)`,
/// relative to the block, each cut to the part of it that its column shows.
fn visible_pieces(doc: &Document, node: usize) -> Vec<(usize, f32, f32, f32, f32)> {
    doc.layout_fragments()
        .iter()
        .filter(|fragment| fragment.node_id == node)
        .map(|fragment| {
            let rect = fragment.rect;
            let (top, bottom) = fragment
                .fragmentainer_clip
                .filter(|clip| clip.clip_y)
                .map_or((rect.y, rect.y + rect.height), |clip| {
                    (
                        rect.y.max(clip.rect.y),
                        (rect.y + rect.height).min(clip.rect.y + clip.rect.height),
                    )
                });
            (
                fragment.fragmentainer,
                rect.x,
                top,
                rect.width,
                bottom - top,
            )
        })
        .collect()
}

#[test]
fn a_column_end_breaks_between_the_lines_of_a_block_with_borders_and_padding() {
    // The padding above the block's lines goes with its first line, which
    // ends the first column, and every piece but the last reaches the end of
    // its column. The rest of the lines and the padding below them go on at
    // the top of the second column, and the line after the block in the
    // third. Values match Chromium, also for a border and for a flow root.
    for (block_css, second) in [
        ("display:block;padding:10px 0", 50.0),
        ("display:block;border:5px solid", 45.0),
        ("display:flow-root;padding:10px 0;background:red", 50.0),
    ] {
        let (doc, container, block) =
            lines_around_a_block("height:60px;column-fill:auto", 1, block_css, 3, false);
        assert_eq!(box_rect(&doc, block).1, 20.0, "{block_css}");
        assert_eq!(
            visible_pieces(&doc, block),
            [(0, 0.0, 0.0, 40.0, 40.0), (1, 60.0, -20.0, 40.0, second)],
            "{block_css}"
        );
        assert_eq!(
            column_ranges(&doc, container),
            [(0, 1, 0, 0.0, 0.0), (1, 2, 2, 120.0, 0.0)],
            "{block_css}"
        );
    }
}

#[test]
fn the_pieces_of_a_block_with_borders_and_padding_paint_them_at_its_ends_only() {
    // The second piece starts above its column, by the padding or border
    // above the lines, and a piece followed by another paints past its column
    // end by the border below them, so the column cuts both off where the
    // block breaks. Padding below the lines is as blank as the rest of the
    // first piece, which the column leaves uncut, as the ink of its lines.
    for (block_css, pieces, clips) in [
        (
            "display:block;padding:10px 0",
            [(0, 0.0, 0.0, 40.0, 40.0), (1, 60.0, -30.0, 40.0, 60.0)],
            [false, true],
        ),
        (
            "display:block;border:5px solid",
            [(0, 0.0, 0.0, 40.0, 45.0), (1, 60.0, -25.0, 40.0, 50.0)],
            [true, true],
        ),
    ] {
        let (doc, _, block) =
            lines_around_a_block("height:60px;column-fill:auto", 1, block_css, 3, false);
        assert_eq!(pieces_of(&doc, block), pieces, "{block_css}");
        let clipped: Vec<bool> = doc
            .layout_fragments()
            .iter()
            .filter(|fragment| fragment.node_id == block)
            .map(|fragment| fragment.fragmentainer_clip.is_some())
            .collect();
        assert_eq!(clipped, clips, "{block_css}");
        // The second piece draws its lines from its own content box.
        assert_eq!(
            block_ranges(&doc, block)[1],
            (1, 3, 1, 60.0, pieces[1].2),
            "{block_css}"
        );
    }
}

#[test]
fn a_block_with_borders_and_padding_moves_on_whole_when_its_first_line_does_not_fit() {
    // The padding or border above the block and its first line need more
    // than the 20px two lines leave of the first column, so the block starts
    // the second, which ends after its lines there. Values match Chromium.
    for (block_css, inner, pieces) in [
        (
            "display:block;padding-top:10px",
            3,
            [(1, 0.0, 0.0, 40.0, 60.0), (2, 60.0, 0.0, 40.0, 20.0)],
        ),
        (
            "display:block;border-top:5px solid",
            4,
            [(1, 0.0, 0.0, 40.0, 60.0), (2, 60.0, 0.0, 40.0, 40.0)],
        ),
    ] {
        let (doc, _, block) =
            lines_around_a_block("height:60px;column-fill:auto", 2, block_css, inner, false);
        assert_eq!(box_rect(&doc, block).0, 60.0, "{block_css}");
        assert_eq!(visible_pieces(&doc, block), pieces, "{block_css}");
    }
}

#[test]
fn a_piece_of_a_block_of_lines_reaches_the_end_of_its_column() {
    // A plain block's first line leaves 10px of the 50px column below it,
    // and the padding below a block's last line takes it to the next column
    // with that line: either way the first piece reaches the column end.
    // Values match Chromium.
    for (container_css, block_css, inner, pieces) in [
        (
            "height:50px;column-fill:auto",
            "display:block",
            3,
            [(0, 0.0, 0.0, 40.0, 30.0), (1, 60.0, -20.0, 40.0, 40.0)],
        ),
        (
            "height:60px;column-fill:auto",
            "display:block;padding-bottom:30px",
            2,
            [(0, 0.0, 0.0, 40.0, 40.0), (1, 60.0, -20.0, 40.0, 50.0)],
        ),
    ] {
        let (doc, _, block) = lines_around_a_block(container_css, 1, block_css, inner, false);
        assert_eq!(box_rect(&doc, block).1, 20.0, "{block_css}");
        assert_eq!(visible_pieces(&doc, block), pieces, "{block_css}");
    }
}

#[test]
fn the_balance_breaks_between_the_lines_of_a_block_with_borders_and_padding() {
    // The borders and padding count with the lines towards the even share
    // of each column. Values match Chromium.
    for (before, block_css, height, pieces) in [
        (
            2,
            "display:block;padding:5px 0",
            85.0,
            [(0, 0.0, 0.0, 40.0, 45.0), (1, 60.0, -40.0, 40.0, 45.0)],
        ),
        (
            2,
            "display:block;border:2px solid",
            82.0,
            [(0, 0.0, 0.0, 40.0, 42.0), (1, 60.0, -40.0, 40.0, 42.0)],
        ),
        // The block keeps two of its lines on each side of the break.
        (
            1,
            "display:block;padding:10px 0;orphans:2;widows:2",
            90.0,
            [(0, 0.0, 0.0, 40.0, 70.0), (1, 60.0, -20.0, 40.0, 50.0)],
        ),
    ] {
        let (doc, container, block) = lines_around_a_block("", before, block_css, 4, true);
        assert_eq!(
            doc.nodes[container].layout.size.height, height,
            "{block_css}"
        );
        assert_eq!(visible_pieces(&doc, block), pieces, "{block_css}");
    }
}

#[test]
fn the_first_baseline_of_columns_is_below_the_padding_above_a_block_of_lines() {
    // The block's line is 10px down its first column, and the second column
    // starts with a block without a baseline. Values match Chromium.
    let offset = baseline_offset_of_columns(|doc, columns| {
        let block =
            doc.append_element(Some(columns), "div", Some("display:block;padding-top:10px"));
        doc.append_text(block, "s");
        doc.append_element(
            Some(columns),
            "div",
            Some("display:block;height:40px;break-inside:avoid"),
        );
        doc.append_text(columns, "x");
    });
    assert_eq!(offset, 10.0);
}

#[test]
fn a_block_of_lines_that_avoids_breaks_starts_the_next_column_and_breaks_only_there() {
    // A block that avoids breaks inside it and does not fit what the lines
    // before it leave of the first 60px column starts the second. One that
    // fits stays whole there; one taller than a column breaks between its
    // lines all the same, also at the top of the first column, where no
    // earlier break would help. Values match Chromium.
    let whole: &[(usize, f32, f32, f32, f32)] = &[];
    for (before, block_css, inner, x, pieces) in [
        (2, "display:block;break-inside:avoid", 2, 60.0, whole),
        (
            1,
            "display:block;break-inside:avoid",
            4,
            60.0,
            &[(1, 0.0, 0.0, 40.0, 60.0), (2, 60.0, 0.0, 40.0, 20.0)][..],
        ),
        (
            1,
            "display:block;break-inside:avoid-column",
            4,
            60.0,
            &[(1, 0.0, 0.0, 40.0, 60.0), (2, 60.0, 0.0, 40.0, 20.0)][..],
        ),
        (
            0,
            "display:block;break-inside:avoid",
            4,
            0.0,
            &[(0, 0.0, 0.0, 40.0, 60.0), (1, 60.0, 0.0, 40.0, 20.0)][..],
        ),
        (
            1,
            "display:block;break-inside:avoid;padding:10px 0",
            3,
            60.0,
            &[(1, 0.0, 0.0, 40.0, 60.0), (2, 60.0, 0.0, 40.0, 30.0)][..],
        ),
    ] {
        let (doc, _, block) = lines_around_a_block(
            "height:60px;column-fill:auto",
            before,
            block_css,
            inner,
            false,
        );
        assert_eq!(box_rect(&doc, block).0, x, "{block_css} after {before}");
        assert_eq!(box_rect(&doc, block).1, 0.0, "{block_css} after {before}");
        assert_eq!(
            visible_pieces(&doc, block),
            pieces,
            "{block_css} after {before}"
        );
    }
}

#[test]
fn the_balance_keeps_a_block_of_lines_that_avoids_breaks_whole() {
    // Two lines and a block of two that avoids breaks inside it balance at
    // 80px, with the block whole in the first column, and a block of six
    // after a line at 140px, or at the top of the first column at 120px:
    // the columns grow until the block fits one. Values match Chromium.
    for (before, inner, line_after, height) in [
        (2, 2, true, 80.0),
        (1, 6, false, 140.0),
        (0, 6, false, 120.0),
    ] {
        let (doc, container, block) = lines_around_a_block(
            "",
            before,
            "display:block;break-inside:avoid",
            inner,
            line_after,
        );
        assert_eq!(doc.nodes[container].layout.size.height, height);
        assert_eq!(box_rect(&doc, block).0, 0.0);
        assert!(pieces_of(&doc, block).is_empty());
    }
}

#[test]
fn the_balance_breaks_a_block_that_avoids_breaks_only_at_the_height_of_the_container() {
    // An 80px container cannot grow its columns to hold a block of six lines
    // that avoids breaks inside it, so the block breaks after four, and an
    // empty 120px block that does the same keeps a whole column when the
    // container has no height. Values match Chromium.
    let (doc, container, block) = lines_around_a_block(
        "height:80px",
        0,
        "display:block;break-inside:avoid",
        6,
        false,
    );
    assert_eq!(doc.nodes[container].layout.size.height, 80.0);
    assert_eq!(
        visible_pieces(&doc, block),
        [(0, 0.0, 0.0, 40.0, 80.0), (1, 60.0, 0.0, 40.0, 40.0)]
    );
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Box("display:block;height:120px;break-inside:avoid"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 120.0);
    assert!(pieces_of(&doc, boxes[0]).is_empty());
}

#[test]
fn an_empty_block_that_avoids_breaks_starts_the_next_column_and_is_cut_only_there() {
    // A 100px block that avoids breaks inside it starts the second 60px
    // column, below the first line, and the column end cuts it there; a 40px
    // one below two lines goes on whole. Values match Chromium.
    let (mut doc, _, boxes) = column_container(
        "height:60px;column-fill:auto",
        &[
            Part::Lines(1),
            Part::Box("display:block;height:100px;break-inside:avoid"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(box_rect(&doc, boxes[0]), (60.0, 0.0, 40.0, 100.0));
    assert_eq!(
        visible_pieces(&doc, boxes[0]),
        [(1, 0.0, 0.0, 40.0, 60.0), (2, 60.0, 0.0, 40.0, 40.0)]
    );
    let (mut doc, _, boxes) = column_container(
        "height:60px;column-fill:auto",
        &[
            Part::Lines(2),
            Part::Box("display:block;height:40px;break-inside:avoid"),
            Part::Lines(1),
        ],
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(box_rect(&doc, boxes[0]), (60.0, 0.0, 40.0, 40.0));
    assert!(pieces_of(&doc, boxes[0]).is_empty());
}

#[test]
fn a_block_among_lines_that_fits_its_column_again_forgets_its_columns() {
    // Laid out first in 60px columns, the block breaks between its lines; in
    // taller columns it fits the first and paints its lines where it stands.
    let (mut doc, _, block) =
        lines_around_a_block("height:60px;column-fill:auto", 2, "display:block", 3, false);
    assert_eq!(pieces_of(&doc, block).len(), 2);
    let container = doc.nodes[block].parent.expect("container");
    let _ = doc.set_element_attribute(
        container,
        "style",
        "display:block;width:100px;column-count:2;column-gap:20px;orphans:1;widows:1;height:120px;column-fill:auto",
    );
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert!(pieces_of(&doc, block).is_empty());
    assert!(doc.nodes[block].ifc_multicol_fragments().is_none());
}

#[test]
fn the_pieces_of_a_wrapper_whose_boxes_overflow_its_height_do_not_clip_them() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:300px;height:20px;columns:3;column-gap:0;column-fill:auto"),
    );
    let wrapper = doc.append_element(
        Some(parent),
        "div",
        Some("display:block;height:10px;background:red"),
    );
    let content = doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;height:50px;background:blue"),
    );
    layout_nested_flex_float_fixture(&mut doc);
    // The wrapper ends 10px down its first column, and the box it holds goes
    // on through the next two: each piece leaves the whole of its column to
    // what overflows there.
    let pieces: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == wrapper)
        .map(|fragment| {
            let clip = fragment.fragmentainer_clip.expect("a clip");
            (fragment.fragmentainer, clip.rect.y, clip.rect.height)
        })
        .collect();
    assert_eq!(pieces.len(), 3, "{pieces:?}");
    for (column, y, height) in pieces {
        assert!(
            y <= 0.0 && y + height >= 20.0,
            "column {column}: clip from {y} by {height}"
        );
    }
    let boxes: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == content)
        .map(|fragment| fragment.fragmentainer)
        .collect();
    assert_eq!(boxes, vec![0, 1, 2]);
}

#[test]
fn a_column_end_comes_between_a_block_and_its_first_line_only_at_the_column_top() {
    // The border or padding above the first line leaves it no room in the
    // 60px column it starts at the top of, so the line goes on in the next,
    // and the first piece holds only the edge: as tall as the column, or as
    // the edge when that is taller. Below a line, a 50px edge starts the
    // second column, and its first line the third. Values match Chromium.
    for (before, block_css, inner, x, pieces) in [
        (
            0,
            "display:block;padding-top:50px",
            2,
            0.0,
            [(0, 0.0, 0.0, 40.0, 60.0), (1, 60.0, 0.0, 40.0, 40.0)],
        ),
        (
            0,
            "display:block;padding-top:70px",
            2,
            0.0,
            [(0, 0.0, 0.0, 40.0, 70.0), (1, 60.0, 0.0, 40.0, 40.0)],
        ),
        (
            0,
            "display:block;border-top:45px solid",
            3,
            0.0,
            [(0, 0.0, 0.0, 40.0, 60.0), (1, 60.0, 0.0, 40.0, 60.0)],
        ),
        (
            1,
            "display:block;padding-top:50px",
            2,
            60.0,
            [(1, 0.0, 0.0, 40.0, 60.0), (2, 60.0, 0.0, 40.0, 40.0)],
        ),
    ] {
        let (doc, _, block) = lines_around_a_block(
            "height:60px;column-fill:auto",
            before,
            block_css,
            inner,
            false,
        );
        assert_eq!(box_rect(&doc, block).0, x, "{block_css} after {before}");
        assert_eq!(
            visible_pieces(&doc, block),
            pieces,
            "{block_css} after {before}"
        );
    }
    // Balanced, the first column takes the edge and the first line.
    let (doc, container, block) =
        lines_around_a_block("", 0, "display:block;padding-top:50px", 3, false);
    assert_eq!(doc.nodes[container].layout.size.height, 70.0);
    assert_eq!(
        visible_pieces(&doc, block),
        [(0, 0.0, 0.0, 40.0, 70.0), (1, 60.0, 0.0, 40.0, 40.0)]
    );
    // Where `orphans` and `widows` cannot both hold, the break stays below
    // the first two lines rather than leaving the padding alone in the
    // column, as in Chromium.
    let (doc, _, block) = lines_around_a_block(
        "height:60px;column-fill:auto",
        0,
        "display:block;padding-top:10px;orphans:2;widows:2",
        3,
        false,
    );
    assert_eq!(
        visible_pieces(&doc, block),
        [(0, 0.0, 0.0, 40.0, 60.0), (1, 60.0, 0.0, 40.0, 20.0)]
    );
}

#[test]
fn a_column_end_comes_between_a_block_and_its_last_line_only_where_that_line_starts_a_column() {
    // The padding below the last line does not fit with it, so the line
    // goes on in the next column, and when the two do not fit that one
    // either, the padding takes the column after it on its own. The piece
    // with that line ends with it. Values match Chromium, whatever the
    // `orphans` and `widows` of the block.
    for (before, block_css, inner, y, pieces) in [
        (
            0,
            "display:block;padding-bottom:50px",
            2,
            0.0,
            [
                (0, 0.0, 0.0, 40.0, 60.0),
                (1, 60.0, 0.0, 40.0, 20.0),
                (2, 120.0, 0.0, 40.0, 50.0),
            ],
        ),
        (
            0,
            "display:block;padding-bottom:70px",
            2,
            0.0,
            [
                (0, 0.0, 0.0, 40.0, 60.0),
                (1, 60.0, 0.0, 40.0, 20.0),
                (2, 120.0, 0.0, 40.0, 70.0),
            ],
        ),
        (
            1,
            "display:block;padding-bottom:45px",
            2,
            20.0,
            [
                (0, 0.0, 0.0, 40.0, 40.0),
                (1, 60.0, -20.0, 40.0, 20.0),
                (2, 120.0, -20.0, 40.0, 45.0),
            ],
        ),
        (
            0,
            "display:block;padding-bottom:50px;orphans:2;widows:2",
            3,
            0.0,
            [
                (0, 0.0, 0.0, 40.0, 60.0),
                (1, 60.0, 0.0, 40.0, 20.0),
                (2, 120.0, 0.0, 40.0, 50.0),
            ],
        ),
    ] {
        let (doc, _, block) = lines_around_a_block(
            "height:60px;column-fill:auto",
            before,
            block_css,
            inner,
            false,
        );
        assert_eq!(box_rect(&doc, block).1, y, "{block_css}");
        assert_eq!(visible_pieces(&doc, block), pieces, "{block_css}");
    }
}

/// How far below the top of an inline-block column container, two columns
/// 40px wide, with `css` and the content `fill` adds, its baseline lies: the
/// baseline of a box of one line beside it, which sits on it.
fn last_baseline_of_inline_columns(css: &str, fill: impl FnOnce(&mut Document, usize)) -> f32 {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:20px/20px Ahem"));
    let columns = doc.append_element(
        Some(body),
        "div",
        Some(
            format!(
                "display:inline-block;width:100px;column-count:2;column-gap:20px;\
                 orphans:1;widows:1;{css}"
            )
            .as_str(),
        ),
    );
    fill(&mut doc, columns);
    let beside = doc.append_element(Some(body), "div", Some("display:inline-block"));
    doc.append_text(beside, "x");
    lay_out_in_ahem(&mut doc, 400.0, 400.0);
    // The line of the box beside has its baseline 16px below its top.
    doc.nodes[beside].layout.location.y + 16.0 - doc.nodes[columns].layout.location.y
}

/// `count` lines of `text` in `parent`, one below the other.
fn broken_lines(doc: &mut Document, parent: usize, count: usize, text: &str) {
    for line in 0..count {
        if line > 0 {
            doc.append_element(Some(parent), "br", None::<&str>);
        }
        doc.append_text(parent, text);
    }
}

#[test]
fn an_inline_block_of_columns_sits_on_the_lowest_baseline_of_its_columns() {
    // Three lines balance to two in the first column and one in the second,
    // so the last line is not the lowest: the second line is, 20px down.
    // Values match Chromium.
    assert_eq!(
        last_baseline_of_inline_columns("", |doc, columns| broken_lines(doc, columns, 3, "x")),
        36.0
    );
    // Columns that fill in turn: three lines in the first, one in the second.
    assert_eq!(
        last_baseline_of_inline_columns("height:60px;column-fill:auto", |doc, columns| {
            broken_lines(doc, columns, 4, "x");
        }),
        56.0
    );
    // A box with no baseline that ends the first column leaves the lowest
    // baseline to the lines of the second.
    assert_eq!(
        last_baseline_of_inline_columns("height:60px;column-fill:auto", |doc, columns| {
            broken_lines(doc, columns, 2, "x");
            doc.append_element(Some(columns), "div", Some("display:block;height:20px"));
            broken_lines(doc, columns, 3, "x");
        }),
        56.0
    );
}

#[test]
fn an_inline_block_of_columns_sits_on_the_lowest_line_of_a_block_of_lines_in_them() {
    // A line, then a block of lines that the columns break between its lines,
    // whatever follows it. Values match Chromium.
    for (css, block_css, inner, after, baseline) in [
        ("", "display:block", 3, false, 36.0),
        ("", "display:block;padding-bottom:10px", 3, false, 36.0),
        ("", "display:block", 3, true, 56.0),
        (
            "height:60px;column-fill:auto",
            "display:block",
            3,
            false,
            56.0,
        ),
    ] {
        let found = last_baseline_of_inline_columns(css, |doc, columns| {
            broken_lines(doc, columns, 1, "x");
            let block = doc.append_element(Some(columns), "div", Some(block_css));
            broken_lines(doc, block, inner, "y");
            if after {
                doc.append_text(columns, "z");
            }
        });
        assert_eq!(found, baseline, "{css} {block_css} {after}");
    }
    // A short block after four lines ends the second column, whose lines sit
    // above the last of the first.
    assert_eq!(
        last_baseline_of_inline_columns("", |doc, columns| {
            broken_lines(doc, columns, 4, "x");
            let block = doc.append_element(Some(columns), "div", Some("display:block"));
            doc.append_text(block, "y");
        }),
        56.0
    );
}

#[test]
fn an_inline_block_of_columns_sits_on_its_last_spanner_with_a_baseline() {
    // A spanner with a line below the columns gives the baseline; one without
    // leaves it to the columns above it. Below a spanner, the second group
    // gives it. Values match Chromium.
    assert_eq!(
        last_baseline_of_inline_columns("", |doc, columns| {
            broken_lines(doc, columns, 3, "x");
            text_spanner(doc, columns, "");
        }),
        56.0
    );
    assert_eq!(
        last_baseline_of_inline_columns("", |doc, columns| {
            broken_lines(doc, columns, 3, "x");
            doc.append_element(
                Some(columns),
                "div",
                Some("display:block;column-span:all;height:10px"),
            );
        }),
        36.0
    );
    assert_eq!(
        last_baseline_of_inline_columns("", |doc, columns| {
            broken_lines(doc, columns, 3, "x");
            text_spanner(doc, columns, "");
            broken_lines(doc, columns, 3, "x");
        }),
        96.0
    );
}

#[test]
fn an_inline_block_of_columns_sits_on_the_last_line_of_a_spanner_or_block_that_ends_them() {
    // The last line of a spanner of two lines, the line inside a scroll
    // container that spans the columns, the lowest line of a `flow-root`
    // across the columns, and the lowest line of a lone block of lines.
    // Values match Chromium.
    assert_eq!(
        last_baseline_of_inline_columns("", |doc, columns| {
            broken_lines(doc, columns, 3, "x");
            let spanner =
                doc.append_element(Some(columns), "div", Some("display:block;column-span:all"));
            broken_lines(doc, spanner, 2, "s");
        }),
        76.0
    );
    assert_eq!(
        last_baseline_of_inline_columns("", |doc, columns| {
            broken_lines(doc, columns, 3, "x");
            let spanner = doc.append_element(
                Some(columns),
                "div",
                Some("display:block;column-span:all;overflow:hidden;margin-bottom:10px"),
            );
            doc.append_text(spanner, "s");
        }),
        56.0
    );
    assert_eq!(
        last_baseline_of_inline_columns("", |doc, columns| {
            broken_lines(doc, columns, 1, "x");
            let block = doc.append_element(Some(columns), "div", Some("display:flow-root"));
            broken_lines(doc, block, 3, "y");
        }),
        36.0
    );
    assert_eq!(
        last_baseline_of_inline_columns("", |doc, columns| {
            let block = doc.append_element(Some(columns), "div", Some("display:block"));
            broken_lines(doc, block, 5, "y");
        }),
        56.0
    );
}

#[test]
fn an_inline_block_around_columns_sits_on_the_lowest_baseline_of_the_columns() {
    // Three lines balance to two in the first column and one in the second;
    // a spanner of one line below them gives its own baseline instead.
    // Values match Chromium.
    for (spanner, baseline) in [(false, 36.0), (true, 56.0)] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0;font:20px/20px Ahem"));
        let wrapper = doc.append_element(Some(body), "div", Some("display:inline-block"));
        let columns = doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;width:100px;column-count:2;column-gap:20px;orphans:1;widows:1"),
        );
        broken_lines(&mut doc, columns, 3, "x");
        if spanner {
            text_spanner(&mut doc, columns, "");
        }
        let beside = doc.append_element(Some(body), "div", Some("display:inline-block"));
        doc.append_text(beside, "x");
        lay_out_in_ahem(&mut doc, 400.0, 400.0);
        assert_eq!(
            doc.nodes[beside].layout.location.y + 16.0 - doc.nodes[wrapper].layout.location.y,
            baseline,
            "spanner: {spanner}"
        );
    }
}

#[test]
fn an_inline_block_around_aligned_columns_sits_on_their_shifted_lowest_baseline() {
    // Three lines in columns 100px tall with their content aligned to the end
    // or the center: the lowest baseline moves down with the content.
    // Values match Chromium.
    for (css, baseline) in [
        ("height:100px;column-fill:auto;align-content:end", 96.0),
        ("height:100px;align-content:end", 96.0),
        ("height:100px;column-fill:auto;align-content:center", 76.0),
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("margin:0;font:20px/20px Ahem"));
        let wrapper = doc.append_element(Some(body), "div", Some("display:inline-block"));
        let columns = doc.append_element(
            Some(wrapper),
            "div",
            Some(
                format!(
                    "display:block;width:100px;column-count:2;column-gap:20px;\
                     orphans:1;widows:1;{css}"
                )
                .as_str(),
            ),
        );
        broken_lines(&mut doc, columns, 3, "x");
        let beside = doc.append_element(Some(body), "div", Some("display:inline-block"));
        doc.append_text(beside, "x");
        lay_out_in_ahem(&mut doc, 400.0, 400.0);
        assert_eq!(
            doc.nodes[beside].layout.location.y + 16.0 - doc.nodes[wrapper].layout.location.y,
            baseline,
            "{css}"
        );
    }
}

/// The border box of `node` in the content box of the column container
/// `container`, as `(x, y, width, height)`.
fn rect_in(doc: &Document, container: usize, node: usize) -> (f32, f32, f32, f32) {
    let (mut x, mut y, width, height) = box_rect(doc, node);
    let mut parent = doc.nodes[node].parent;
    while let Some(id) = parent.filter(|&id| id != container) {
        x += doc.nodes[id].layout.location.x;
        y += doc.nodes[id].layout.location.y;
        parent = doc.nodes[id].parent;
    }
    (x, y, width, height)
}

/// A column container whose own lines are `before` lines, then a plain block
/// holding the blocks of `inner`, each of its CSS with its lines, and, when
/// `line_after`, a span with one line, laid out. The document, the container,
/// the outer block and its blocks.
fn lines_around_nested_blocks(
    container_css: &str,
    before: usize,
    inner: &[(&str, usize)],
    line_after: bool,
) -> (Document, usize, usize, Vec<usize>) {
    let (mut doc, container, boxes) = column_container(
        container_css,
        &[Part::Lines(before), Part::Box("display:block")],
    );
    let blocks = inner
        .iter()
        .map(|&(css, lines)| {
            let block = doc.append_element(Some(boxes[0]), "div", Some(css));
            append_lines(&mut doc, block, lines, "y");
            block
        })
        .collect();
    if line_after {
        let tail = doc.append_element(Some(container), "span", None::<&str>);
        doc.append_text(tail, "x");
    }
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    (doc, container, boxes[0], blocks)
}

/// The visible pieces of `node` as `(column, x, y, width, height)` in the
/// content box of the column container `container`, wherever the fragment
/// tree puts them: a piece that stands in a piece of another box is placed
/// from that one.
fn placed_pieces(
    doc: &Document,
    container: usize,
    node: usize,
) -> Vec<(usize, f32, f32, f32, f32)> {
    let fragments = doc.layout_fragments();
    let origin = |mut id: usize| {
        let (mut x, mut y) = (0.0, 0.0);
        loop {
            let fragment = &fragments[id];
            x += fragment.rect.x;
            y += fragment.rect.y;
            match fragment.parent {
                Some(parent) => id = parent,
                None => {
                    let (base_x, base_y, ..) = rect_in(doc, container, fragment.node_id);
                    return (x + base_x, y + base_y);
                }
            }
        }
    };
    fragments
        .iter()
        .enumerate()
        .filter(|(_, fragment)| fragment.node_id == node)
        .map(|(id, fragment)| {
            let (x, y) = origin(id);
            let rect = fragment.rect;
            let (top, bottom) = fragment
                .fragmentainer_clip
                .filter(|clip| clip.clip_y)
                .map_or((rect.y, rect.y + rect.height), |clip| {
                    (
                        rect.y.max(clip.rect.y),
                        (rect.y + rect.height).min(clip.rect.y + clip.rect.height),
                    )
                });
            (
                fragment.fragmentainer,
                x,
                y + top - rect.y,
                rect.width,
                bottom - top,
            )
        })
        .collect()
}

#[test]
fn a_column_end_breaks_between_the_lines_of_a_block_inside_a_block_among_lines() {
    // A plain block that holds a block of three lines, after a line: the
    // columns balance at 40px, and the column end breaks between the lines
    // of the inner block. Values match Chromium.
    let (mut doc, container, outer, blocks) =
        lines_around_nested_blocks("", 1, &[("display:block", 3)], false);
    // A second layout of the document places the block alike.
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 40.0);
    assert_eq!(rect_in(&doc, container, outer).1, 20.0);
    assert_eq!(rect_in(&doc, container, blocks[0]), (0.0, 20.0, 40.0, 60.0));
    assert_eq!(
        placed_pieces(&doc, container, blocks[0]),
        [(0, 0.0, 20.0, 40.0, 20.0), (1, 60.0, 0.0, 40.0, 40.0)]
    );
    assert_eq!(
        placed_pieces(&doc, container, outer),
        [(0, 0.0, 20.0, 40.0, 20.0), (1, 60.0, 0.0, 40.0, 40.0)]
    );
    // With border and padding, which go with its first and last lines.
    let (doc, container, _, blocks) = lines_around_nested_blocks(
        "",
        1,
        &[("display:block;padding-top:10px;border-bottom:5px solid", 3)],
        false,
    );
    assert_eq!(doc.nodes[container].layout.size.height, 50.0);
    assert_eq!(rect_in(&doc, container, blocks[0]).1, 20.0);
    assert_eq!(
        placed_pieces(&doc, container, blocks[0]),
        [(0, 0.0, 20.0, 40.0, 30.0), (1, 60.0, 0.0, 40.0, 45.0)]
    );
    // A relative offset moves the block from where the flow puts it, which
    // the column end breaks.
    let (doc, container, _, blocks) = lines_around_nested_blocks(
        "",
        1,
        &[("display:block;position:relative;top:30px", 3)],
        false,
    );
    assert_eq!(doc.nodes[container].layout.size.height, 40.0);
    assert_eq!(rect_in(&doc, container, blocks[0]).1, 50.0);
    assert_eq!(
        placed_pieces(&doc, container, blocks[0]),
        [(0, 0.0, 50.0, 40.0, 20.0), (1, 60.0, 30.0, 40.0, 40.0)]
    );
    // In columns that fill in turn, after two lines.
    let (doc, container, _, blocks) = lines_around_nested_blocks(
        "height:60px;column-fill:auto",
        2,
        &[("display:block", 3)],
        true,
    );
    assert_eq!(rect_in(&doc, container, blocks[0]), (0.0, 40.0, 40.0, 60.0));
    assert_eq!(
        placed_pieces(&doc, container, blocks[0]),
        [(0, 0.0, 40.0, 40.0, 20.0), (1, 60.0, 0.0, 40.0, 40.0)]
    );
}

#[test]
fn a_column_end_comes_between_the_blocks_of_a_block_among_lines() {
    // Two blocks of two lines in a plain block, after a line: the columns
    // balance at 60px, the first block ends the first column and the second
    // starts the next. Values match Chromium.
    let (doc, container, _, blocks) =
        lines_around_nested_blocks("", 1, &[("display:block", 2), ("display:block", 2)], false);
    assert_eq!(doc.nodes[container].layout.size.height, 60.0);
    assert_eq!(rect_in(&doc, container, blocks[0]), (0.0, 20.0, 40.0, 40.0));
    assert_eq!(rect_in(&doc, container, blocks[1]), (60.0, 0.0, 40.0, 40.0));
    assert_eq!(
        placed_pieces(&doc, container, blocks[0]),
        [(0, 0.0, 20.0, 40.0, 40.0)]
    );
    assert_eq!(
        placed_pieces(&doc, container, blocks[1]),
        [(1, 60.0, 0.0, 40.0, 40.0)]
    );
    // The column end cuts the margin above the second block.
    let (doc, container, _, blocks) = lines_around_nested_blocks(
        "height:60px;column-fill:auto",
        2,
        &[("display:block", 1), ("display:block;margin-top:10px", 2)],
        true,
    );
    assert_eq!(rect_in(&doc, container, blocks[0]), (0.0, 40.0, 40.0, 20.0));
    assert_eq!(rect_in(&doc, container, blocks[1]), (60.0, 0.0, 40.0, 40.0));
}

#[test]
fn a_column_end_breaks_between_the_lines_of_a_block_two_blocks_deep() {
    // A block of three lines in a plain block in another, between two lines
    // of the paragraph: the columns balance at 60px, and the second column
    // takes the last line of the block and the line after it. Values match
    // Chromium.
    let (mut doc, container, boxes) =
        column_container("", &[Part::Lines(1), Part::Box("display:block")]);
    let middle = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    let block = doc.append_element(Some(middle), "div", Some("display:block"));
    append_lines(&mut doc, block, 3, "y");
    doc.append_text(container, "x");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 60.0);
    assert_eq!(rect_in(&doc, container, middle), (0.0, 20.0, 40.0, 60.0));
    assert_eq!(rect_in(&doc, container, block), (0.0, 20.0, 40.0, 60.0));
    assert_eq!(
        placed_pieces(&doc, container, block),
        [(0, 0.0, 20.0, 40.0, 40.0), (1, 60.0, 0.0, 40.0, 20.0)]
    );
    assert_eq!(
        column_ranges(&doc, container),
        [(0, 1, 0, 0.0, 0.0), (1, 2, 1, 60.0, 20.0)]
    );
}

#[test]
fn a_block_among_lines_that_holds_a_block_without_lines_moves_whole() {
    // A block of one line and an empty 20px block in a plain block fill the
    // first column, and the two lines after them the second. Values match
    // Chromium.
    let (mut doc, container, boxes) = column_container("", &[Part::Box("display:block")]);
    let block = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    append_lines(&mut doc, block, 1, "y");
    doc.append_element(Some(boxes[0]), "div", Some("display:block;height:20px"));
    append_lines(&mut doc, container, 2, "x");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 40.0);
    assert_eq!(rect_in(&doc, container, boxes[0]), (0.0, 0.0, 40.0, 40.0));
    assert_eq!(rect_in(&doc, container, block), (0.0, 0.0, 40.0, 20.0));
    assert_eq!(column_ranges(&doc, container), [(0, 2, 1, 60.0, 0.0)]);
}

#[test]
fn white_space_or_hidden_blocks_between_the_blocks_of_a_block_among_lines_let_it_break() {
    // Collapsible white space around the blocks generates nothing, nor does
    // a block with `display: none`. Values match Chromium.
    let (mut doc, container, boxes) =
        column_container("", &[Part::Lines(1), Part::Box("display:block")]);
    doc.append_text(boxes[0], "  ");
    let hidden = doc.append_element(Some(boxes[0]), "div", Some("display:none"));
    doc.append_text(hidden, "z");
    let block = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    append_lines(&mut doc, block, 3, "y");
    doc.append_text(boxes[0], " ");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 40.0);
    assert_eq!(
        placed_pieces(&doc, container, block),
        [(0, 0.0, 20.0, 40.0, 20.0), (1, 60.0, 0.0, 40.0, 40.0)]
    );
}

#[test]
fn a_block_that_paints_breaks_between_the_lines_of_its_blocks_in_pieces() {
    // A block with a background around a block of three lines, after a
    // line: each column holds a piece of it, the first to the end of its
    // column, and a piece of the block of lines stands in each. Values match
    // Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[Part::Lines(1), Part::Box("display:block;background:green")],
    );
    let block = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    append_lines(&mut doc, block, 3, "y");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    let both = [(0, 0.0, 20.0, 40.0, 20.0), (1, 60.0, 0.0, 40.0, 40.0)];
    assert_eq!(doc.nodes[container].layout.size.height, 40.0);
    assert_eq!(placed_pieces(&doc, container, boxes[0]), both);
    assert_eq!(placed_pieces(&doc, container, block), both);
    // Its border and padding at the sides narrow the blocks it holds, in
    // each of its pieces.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Lines(1),
            Part::Box(
                "display:block;background:green;border-left:5px solid blue;padding-right:3px",
            ),
        ],
    );
    let first = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    append_lines(&mut doc, first, 2, "y");
    let second = doc.append_element(Some(boxes[0]), "div", Some("display:block;margin-top:10px"));
    append_lines(&mut doc, second, 2, "z");
    let tail = doc.append_element(Some(container), "span", None::<&str>);
    doc.append_text(tail, "x");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 65.0);
    assert_eq!(
        placed_pieces(&doc, container, boxes[0]),
        [(0, 0.0, 20.0, 40.0, 45.0), (1, 60.0, 0.0, 40.0, 40.0)]
    );
    assert_eq!(
        placed_pieces(&doc, container, first),
        [(0, 5.0, 20.0, 32.0, 40.0)]
    );
    assert_eq!(
        placed_pieces(&doc, container, second),
        [(1, 65.0, 0.0, 32.0, 40.0)]
    );
}

#[test]
fn the_blocks_that_paint_among_lines_break_in_as_many_columns_as_they_reach() {
    // Over three columns, and two blocks deep, each with a background.
    // Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "column-count:3;width:160px",
        &[Part::Lines(1), Part::Box("display:block;background:green")],
    );
    let block = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    append_lines(&mut doc, block, 7, "y");
    lay_out_in_ahem(&mut doc, 240.0, 160.0);
    let three = [
        (0, 0.0, 20.0, 40.0, 40.0),
        (1, 60.0, 0.0, 40.0, 60.0),
        (2, 120.0, 0.0, 40.0, 40.0),
    ];
    assert_eq!(doc.nodes[container].layout.size.height, 60.0);
    assert_eq!(placed_pieces(&doc, container, boxes[0]), three);
    assert_eq!(placed_pieces(&doc, container, block), three);
    let (mut doc, container, boxes) = column_container(
        "",
        &[Part::Lines(1), Part::Box("display:block;background:green")],
    );
    let middle = doc.append_element(Some(boxes[0]), "div", Some("display:block;background:blue"));
    let block = doc.append_element(Some(middle), "div", Some("display:block"));
    append_lines(&mut doc, block, 3, "y");
    doc.append_text(container, "x");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    let two = [(0, 0.0, 20.0, 40.0, 40.0), (1, 60.0, 0.0, 40.0, 20.0)];
    assert_eq!(doc.nodes[container].layout.size.height, 60.0);
    for node in [boxes[0], middle, block] {
        assert_eq!(placed_pieces(&doc, container, node), two);
    }
}

#[test]
fn a_block_that_paints_among_lines_in_one_column_stays_whole() {
    // The first block fits the first column and paints as one box; the
    // second breaks over both. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Box("display:block;background:green"),
            Part::Lines(1),
            Part::Box("display:block;background:blue"),
        ],
    );
    let first = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    append_lines(&mut doc, first, 1, "y");
    let second = doc.append_element(Some(boxes[1]), "div", Some("display:block"));
    append_lines(&mut doc, second, 3, "z");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 60.0);
    assert!(pieces_of(&doc, boxes[0]).is_empty());
    assert_eq!(rect_in(&doc, container, first), (0.0, 0.0, 40.0, 20.0));
    let two = [(0, 0.0, 40.0, 40.0, 20.0), (1, 60.0, 0.0, 40.0, 40.0)];
    assert_eq!(placed_pieces(&doc, container, boxes[1]), two);
    assert_eq!(placed_pieces(&doc, container, second), two);
}

#[test]
fn a_block_with_inline_margins_among_lines_breaks_between_its_lines() {
    // A block of three lines with a 5px left margin after a line of the
    // paragraph: the columns balance at 40px, and the second column takes
    // the last two lines of the block, still past its margin. Values match
    // Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[Part::Lines(1), Part::Box("display:block;margin-left:5px")],
    );
    append_lines(&mut doc, boxes[0], 3, "y");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 40.0);
    assert_eq!(
        placed_pieces(&doc, container, boxes[0]),
        [(0, 5.0, 20.0, 35.0, 20.0), (1, 65.0, 0.0, 35.0, 40.0)]
    );
    // In a right-to-left container the first column is on the right, and
    // the margins narrow the block from both sides.
    let (mut doc, container, boxes) = column_container(
        "direction:rtl",
        &[
            Part::Lines(1),
            Part::Box("display:block;margin-left:5px;margin-right:12px"),
        ],
    );
    append_lines(&mut doc, boxes[0], 3, "y");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 40.0);
    assert_eq!(
        placed_pieces(&doc, container, boxes[0]),
        [(0, 65.0, 20.0, 23.0, 20.0), (1, 5.0, 0.0, 23.0, 40.0)]
    );
}

#[test]
fn the_blocks_with_inline_margins_of_a_block_among_lines_break_between_their_lines() {
    // A block of three lines with 10% margins on both sides and one of two
    // lines with a 3px left margin, in a plain block after a line of the
    // paragraph: the columns balance at 60px, and the second column takes
    // the last line of the first block and the second block. Values match
    // Chromium.
    let (mut doc, container, boxes) =
        column_container("", &[Part::Lines(1), Part::Box("display:block")]);
    let first = doc.append_element(Some(boxes[0]), "div", Some("display:block;margin:0 10%"));
    append_lines(&mut doc, first, 3, "y");
    let second = doc.append_element(Some(boxes[0]), "div", Some("display:block;margin-left:3px"));
    append_lines(&mut doc, second, 2, "z");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 60.0);
    assert_eq!(
        placed_pieces(&doc, container, boxes[0]),
        [(0, 0.0, 20.0, 40.0, 40.0), (1, 60.0, 0.0, 40.0, 60.0)]
    );
    assert_eq!(
        placed_pieces(&doc, container, first),
        [(0, 4.0, 20.0, 32.0, 40.0), (1, 64.0, 0.0, 32.0, 20.0)]
    );
    assert_eq!(
        placed_pieces(&doc, container, second),
        [(1, 63.0, 20.0, 37.0, 40.0)]
    );
}

#[test]
fn a_block_among_lines_with_auto_or_negative_inline_margins_breaks_between_its_lines() {
    // A 20px wide block of three lines centred by `auto` margins after a line
    // of the paragraph: the second column takes its last two lines, centred
    // there too. Values match Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Lines(1),
            Part::Box("display:block;width:20px;margin:0 auto"),
        ],
    );
    append_lines(&mut doc, boxes[0], 3, "y");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 40.0);
    assert_eq!(
        placed_pieces(&doc, container, boxes[0]),
        [(0, 10.0, 20.0, 20.0, 20.0), (1, 70.0, 0.0, 20.0, 40.0)]
    );
    // A block with a margin of -8px on the left, in a plain block, reaches
    // past its column into the gap before it in each column. Values match
    // Chromium.
    let (mut doc, container, boxes) =
        column_container("", &[Part::Lines(1), Part::Box("display:block")]);
    let block = doc.append_element(
        Some(boxes[0]),
        "div",
        Some("display:block;margin-left:-8px"),
    );
    append_lines(&mut doc, block, 3, "y");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 40.0);
    assert_eq!(
        placed_pieces(&doc, container, boxes[0]),
        [(0, 0.0, 20.0, 40.0, 20.0), (1, 60.0, 0.0, 40.0, 40.0)]
    );
    assert_eq!(
        placed_pieces(&doc, container, block),
        [(0, -8.0, 20.0, 48.0, 20.0), (1, 52.0, 0.0, 48.0, 40.0)]
    );
}

#[test]
fn a_block_among_lines_breaks_between_the_lines_of_its_block_below_its_border_and_padding() {
    // A block with 10px of padding above a block of three lines, after a
    // line of the paragraph: the padding keeps to the first line in the
    // first column, and the second column takes the last two lines. Values
    // match Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[Part::Lines(1), Part::Box("display:block;padding-top:10px")],
    );
    let block = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    append_lines(&mut doc, block, 3, "y");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 50.0);
    assert_eq!(
        placed_pieces(&doc, container, boxes[0]),
        [(0, 0.0, 20.0, 40.0, 30.0), (1, 60.0, 0.0, 40.0, 40.0)]
    );
    assert_eq!(
        placed_pieces(&doc, container, block),
        [(0, 0.0, 30.0, 40.0, 20.0), (1, 60.0, 0.0, 40.0, 40.0)]
    );
    // With 4px borders above and below, the border below keeps to the last
    // line, in the second column.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Lines(1),
            Part::Box("display:block;border-top:4px solid;border-bottom:4px solid"),
        ],
    );
    let block = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    append_lines(&mut doc, block, 3, "y");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 44.0);
    assert_eq!(
        placed_pieces(&doc, container, boxes[0]),
        [(0, 0.0, 20.0, 40.0, 24.0), (1, 60.0, 0.0, 40.0, 44.0)]
    );
    assert_eq!(
        placed_pieces(&doc, container, block),
        [(0, 0.0, 24.0, 40.0, 20.0), (1, 60.0, 0.0, 40.0, 40.0)]
    );
}

#[test]
fn the_borders_and_paddings_of_blocks_among_lines_keep_to_the_content_next_to_them() {
    // A block with 10px of padding above and a 5px border below holds one
    // with 4px of padding above a block of four lines, before two lines of
    // the paragraph: the columns balance at 74px, and the border below the
    // blocks keeps to their last line in the second column. Values match
    // Chromium.
    let (mut doc, container, boxes) = column_container(
        "",
        &[Part::Box(
            "display:block;padding-top:10px;border-bottom:5px solid",
        )],
    );
    let middle = doc.append_element(Some(boxes[0]), "div", Some("display:block;padding-top:4px"));
    let block = doc.append_element(Some(middle), "div", Some("display:block"));
    append_lines(&mut doc, block, 4, "y");
    append_lines(&mut doc, container, 2, "x");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 74.0);
    assert_eq!(
        placed_pieces(&doc, container, boxes[0]),
        [(0, 0.0, 0.0, 40.0, 74.0), (1, 60.0, 0.0, 40.0, 25.0)]
    );
    assert_eq!(
        placed_pieces(&doc, container, middle),
        [(0, 0.0, 10.0, 40.0, 64.0), (1, 60.0, 0.0, 40.0, 20.0)]
    );
    assert_eq!(
        placed_pieces(&doc, container, block),
        [(0, 0.0, 14.0, 40.0, 60.0), (1, 60.0, 0.0, 40.0, 20.0)]
    );
    // A block whose 6px border above would be left alone at the end of the
    // first column, after two lines of the paragraph, moves whole to the
    // second.
    let (mut doc, container, boxes) = column_container(
        "",
        &[
            Part::Lines(2),
            Part::Box("display:block;border-top:6px solid;border-bottom:6px solid"),
        ],
    );
    let block = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    append_lines(&mut doc, block, 2, "y");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(doc.nodes[container].layout.size.height, 52.0);
    assert_eq!(rect_in(&doc, container, boxes[0]), (60.0, 0.0, 40.0, 52.0));
    assert_eq!(rect_in(&doc, container, block), (60.0, 6.0, 40.0, 40.0));
}

#[test]
fn a_block_among_lines_ends_its_piece_with_its_content_before_its_border_alone_in_a_column() {
    // In 24px columns, a block with a 6px border below a block of one line
    // starts the second column after a line of the paragraph, and its
    // border, which does not fit there, goes alone to the third: the piece in
    // the second column ends with the line. Values match Chromium.
    let css = "width:160px;column-count:3;height:24px;column-fill:auto";
    let (mut doc, container, boxes) = column_container(
        css,
        &[
            Part::Lines(1),
            Part::Box("display:block;border-bottom:6px solid"),
        ],
    );
    let block = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    append_lines(&mut doc, block, 1, "y");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        placed_pieces(&doc, container, boxes[0]),
        [(1, 60.0, 0.0, 40.0, 20.0), (2, 120.0, 0.0, 40.0, 6.0)]
    );
    assert_eq!(rect_in(&doc, container, block), (60.0, 0.0, 40.0, 20.0));
    // With two lines and 6px of padding below them, the second line takes
    // the third column, and the padding the fourth, past the container.
    let (mut doc, container, boxes) = column_container(
        css,
        &[
            Part::Lines(1),
            Part::Box("display:block;padding-bottom:6px"),
        ],
    );
    let block = doc.append_element(Some(boxes[0]), "div", Some("display:block"));
    append_lines(&mut doc, block, 2, "y");
    lay_out_in_ahem(&mut doc, 180.0, 160.0);
    assert_eq!(
        placed_pieces(&doc, container, boxes[0]),
        [
            (1, 60.0, 0.0, 40.0, 24.0),
            (2, 120.0, 0.0, 40.0, 20.0),
            (3, 180.0, 0.0, 40.0, 6.0)
        ]
    );
    assert_eq!(
        placed_pieces(&doc, container, block),
        [(1, 60.0, 0.0, 40.0, 24.0), (2, 120.0, 0.0, 40.0, 20.0)]
    );
}

#[test]
fn a_column_end_in_the_starting_edges_moves_a_sliced_box_or_ends_the_columns() {
    // A box cut at column ends that starts 10px down its column, with a
    // 20px starting edge: a 25px column ends 15px into the box, inside the
    // edge, so the box moves to the next column. With one column there is
    // none to move to; with two, the move lands in the last one, which the
    // box overflows by 75px.
    let children = [
        StackedChild::atomic(0.0, 10.0),
        StackedChild {
            edges: vec![(0.0, 20.0, false)],
            extents: vec![(0.0, 100.0)],
            ..StackedChild::sliced(10.0, 100.0)
        },
    ];
    assert_eq!(
        fill_stacked_columns_short(&children, 1, 25.0, (1, 1)),
        (false, 25.0, None)
    );
    assert_eq!(
        fill_stacked_columns_short(&children, 2, 25.0, (1, 1)),
        (false, 25.0, Some(75.0))
    );
}

#[test]
fn what_overflows_a_sliced_box_needs_columns_of_its_own() {
    // A 10px box cut at column ends whose content reaches 50px down: in
    // 20px columns the overflow needs three of them, though the box fits
    // in one.
    let children = [StackedChild::sliced(0.0, 10.0).reaching(50.0)];
    assert_eq!(
        fill_stacked_columns(&children, 2, 20.0, (1, 1)),
        (false, 20.0)
    );
    assert_eq!(
        fill_stacked_columns(&children, 3, 20.0, (1, 1)),
        (true, 20.0)
    );
    assert_eq!(balanced_stack_height(&children, 2, 10.0, (1, 1)), 25.0);
}

#[test]
fn an_avoided_column_end_moves_up_to_the_last_break_before_it() {
    // Four 10px boxes, a break avoided between the second and the third:
    // 20px columns end before the second box instead, and the float at the
    // same top goes with it.
    let avoided = |top: f32| StackedChild {
        avoid_before: true,
        ..StackedChild::atomic(top, 10.0)
    };
    let children = [
        StackedChild::atomic(0.0, 10.0),
        StackedChild::atomic(10.0, 10.0),
        StackedChild::atomic(10.0, 10.0),
        avoided(20.0),
        StackedChild::atomic(30.0, 10.0),
    ];
    assert_eq!(
        fill_stacked_columns(&children, 3, 20.0, (1, 1)),
        (true, 20.0)
    );
    assert_eq!(avoided_column_starts(&children, 3, 20.0, (1, 1)), [1]);
    // With no earlier break in the column, the columns have to grow.
    let children = [StackedChild::atomic(0.0, 10.0), avoided(10.0)];
    assert!(!fill_stacked_columns(&children, 2, 15.0, (1, 1)).0);
    assert_eq!(balanced_stack_height(&children, 2, 20.0, (1, 1)), 20.0);
}

#[test]
fn an_avoided_column_end_before_a_box_of_lines_moves_up_too() {
    // A box of two lines whose break before is avoided, after two boxes,
    // that keeps two lines together at its end: the column end before it
    // moves up to before the second box.
    let lines = StackedChild {
        lines: vec![(20.0, 30.0), (30.0, 40.0)],
        avoid_before: true,
        ..StackedChild::atomic(20.0, 20.0)
    };
    let children = [
        StackedChild::atomic(0.0, 10.0),
        StackedChild::atomic(10.0, 10.0),
        lines,
    ];
    assert_eq!(avoided_column_starts(&children, 2, 30.0, (1, 2)), [1]);
    assert_eq!(
        fill_stacked_columns(&children, 2, 30.0, (1, 2)),
        (true, 30.0)
    );
    // A float right before the box that the break is avoided before keeps
    // the column end from moving up to it.
    let children = [
        StackedChild::atomic(0.0, 10.0),
        StackedChild {
            avoid_before: true,
            ..StackedChild::atomic(10.0, 10.0)
        },
        StackedChild::atomic(10.0, 10.0),
        StackedChild {
            avoid_before: true,
            ..StackedChild::atomic(20.0, 10.0)
        },
    ];
    assert!(avoided_column_starts(&children, 2, 25.0, (1, 1)).is_empty());
}

#[test]
fn a_vertical_box_broken_between_columns_overflows_only_where_it_shows() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;writing-mode:vertical-rl;width:100px;height:200px;column-count:2;column-gap:0"),
    );
    let child = doc.append_element(
        Some(container),
        "div",
        Some("display:block;box-sizing:border-box;width:100px;padding-left:10px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = raikiri_traits::PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    assert_eq!(doc.nodes[child].layout.size.width, 100.0);
    let overflow = doc.nodes[container].layout.scrollable_overflow_rect;
    assert!(
        overflow.left >= 0.0 && overflow.right <= 100.0,
        "{overflow:?}"
    );
}

#[test]
fn the_overflow_of_a_right_to_left_vertical_container_is_physical() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:block;writing-mode:vertical-lr;direction:rtl;width:100px;height:200px;column-count:2;column-gap:0",
        ),
    );
    doc.append_element(
        Some(container),
        "div",
        Some("display:block;width:200px;column-span:all"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = raikiri_traits::PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    let overflow = doc.nodes[container].layout.scrollable_overflow_rect;
    assert_eq!((overflow.left, overflow.right), (0.0, 200.0));
    // The parent reads it as physical, not mirrored by the direction.
    let overflow = doc.nodes[body].layout.scrollable_overflow_rect;
    assert!(
        overflow.left >= 0.0 && overflow.right >= 200.0,
        "{overflow:?}"
    );
}

#[test]
fn the_own_lines_of_a_vertical_container_in_overflow_columns_overflow_it() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;writing-mode:vertical-lr;width:10px;height:40px;column-count:2;column-gap:0;column-fill:auto;font-size:10px;line-height:10px"),
    );
    doc.append_text(container, "aaaa bbbb cccc dddd");
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = raikiri_traits::PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    let overflow = doc.nodes[container].layout.scrollable_overflow_rect;
    assert!(overflow.bottom > 40.0, "{overflow:?}");
}

#[test]
fn a_nested_column_child_pushed_by_its_margin_keeps_all_of_itself_in_the_clip() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;columns:2;gap:10px 0;column-height:60px;column-wrap:wrap"),
    );
    let inner = doc.append_element(Some(outer), "div", Some("display:block;columns:2;gap:0"));
    let child = doc.append_element(
        Some(inner),
        "div",
        Some("display:block;height:360px;width:20px;margin-left:10px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = raikiri_traits::PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");
    let pieces: Vec<_> = doc
        .fragment_tree
        .fragments
        .iter()
        .filter(|fragment| fragment.node_id == child)
        .collect();
    assert_eq!(pieces.len(), 8);
    for piece in pieces {
        let clip = piece.fragmentainer_clip.expect("piece clip").rect;
        assert!(clip.x <= piece.rect.x, "{clip:?} {:?}", piece.rect);
        assert!(
            clip.x + clip.width >= piece.rect.x + piece.rect.width,
            "{clip:?} {:?}",
            piece.rect
        );
        assert!((clip.width - 30.0).abs() < 0.01, "{clip:?}");
    }
}
