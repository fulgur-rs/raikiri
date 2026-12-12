use super::*;

#[test]
fn fragment_origins_use_the_fragment_parent_or_the_source_node() {
    let mut fragment = LayoutFragment {
        node_id: 7,
        parent: None,
        fragmentainer: 1,
        rect: FragmentRect {
            x: 60.0,
            y: -20.0,
            width: 40.0,
            height: 40.0,
        },
        fragmentainer_clip: None,
        fragment_index: 1,
        fragment_count: 2,
        line_start: Some(2),
        line_end: Some(4),
    };
    assert_eq!(
        fragment.paint_origin((5.0, 10.0), (2.0, 3.0), (100.0, 200.0)),
        (67.0, -7.0)
    );
    fragment.parent = Some(4);
    assert_eq!(
        fragment.paint_origin((5.0, 10.0), (2.0, 3.0), (100.0, 200.0)),
        (160.0, 180.0)
    );
}

#[test]
fn a_calc_gap_adds_its_pixel_and_percentage_terms() {
    let style = |gap: f32| MulticolStyle {
        rtl: false,
        count: Some(2),
        width: None,
        column_fill: raikiri_style::property::ColumnFillValue::Balance,
        gap,
        gap_percent: Some(10.0),
        height_definite: true,
        horizontal: true,
        orphans: 2,
        widows: 2,
        rows: crate::fragment::ColumnRows::default(),
    };
    let context = FragmentationContext::resolve(200.0, Some(60.0), style(5.0))
        .expect("positive used width should resolve");
    assert!((context.column_gap - 25.0).abs() < f32::EPSILON);
    assert!((context.column_width - 87.5).abs() < f32::EPSILON);
    // A negative sum clamps to zero.
    let context = FragmentationContext::resolve(200.0, Some(60.0), style(-30.0))
        .expect("positive used width should resolve");
    assert_eq!(context.column_gap, 0.0);
}

#[test]
fn an_rtl_context_lays_its_columns_out_from_the_right_edge() {
    let context = FragmentationContext::resolve(
        160.0,
        None,
        MulticolStyle {
            rtl: true,
            count: Some(3),
            width: None,
            column_fill: raikiri_style::property::ColumnFillValue::Balance,
            gap: 20.0,
            gap_percent: None,
            height_definite: false,
            horizontal: true,
            orphans: 2,
            widows: 2,
            rows: crate::fragment::ColumnRows::default(),
        },
    )
    .expect("positive used width should resolve");
    assert_eq!(context.column_width, 40.0);
    assert_eq!(context.column_offset_x(0), 120.0);
    assert_eq!(context.column_offset_x(1), 60.0);
    assert_eq!(context.column_offset_x(2), 0.0);
    // An overflow column continues past the left edge.
    assert_eq!(context.column_offset_x(3), -60.0);
    let ltr = FragmentationContext {
        rtl: false,
        ..context
    };
    assert_eq!(ltr.column_offset_x(0), 0.0);
    assert_eq!(ltr.column_offset_x(3), 180.0);
}

#[test]
fn resolves_count_and_percentage_gap_against_used_width() {
    let context = FragmentationContext::resolve(
        100.0,
        Some(60.0),
        MulticolStyle {
            rtl: false,
            count: Some(2),
            width: None,
            column_fill: raikiri_style::property::ColumnFillValue::Balance,
            gap: 0.0,
            gap_percent: Some(10.0),
            height_definite: true,
            horizontal: true,
            orphans: 2,
            widows: 2,
            rows: crate::fragment::ColumnRows::default(),
        },
    )
    .expect("positive used width should resolve");
    assert_eq!(context.column_count, 2);
    assert!((context.column_gap - 10.0).abs() < f32::EPSILON);
    assert!((context.column_width - 45.0).abs() < f32::EPSILON);
    let second = context.in_column(1, context.column_offset_x(1), 12.0);
    assert_eq!(second.column_index, 1);
    assert_eq!(second.origin_y, 12.0);
    assert!(
        FragmentationContext::resolve(
            0.0,
            None,
            MulticolStyle {
                rtl: false,
                count: None,
                width: None,
                column_fill: raikiri_style::property::ColumnFillValue::Balance,
                gap: 0.0,
                gap_percent: None,
                height_definite: false,
                horizontal: true,
                orphans: 2,
                widows: 2,
                rows: crate::fragment::ColumnRows::default(),
            },
        )
        .is_none()
    );
    let inferred = FragmentationContext::resolve(
        100.0,
        None,
        MulticolStyle {
            rtl: false,
            count: None,
            width: Some(30.0),
            column_fill: raikiri_style::property::ColumnFillValue::Balance,
            gap: 5.0,
            gap_percent: None,
            height_definite: false,
            horizontal: true,
            orphans: 2,
            widows: 2,
            rows: crate::fragment::ColumnRows::default(),
        },
    )
    .expect("auto count should derive from width");
    assert_eq!(inferred.column_count, 3);
    let non_finite_gap = FragmentationContext::resolve(
        100.0,
        None,
        MulticolStyle {
            rtl: false,
            count: Some(1),
            width: None,
            column_fill: raikiri_style::property::ColumnFillValue::Balance,
            gap: f32::NAN,
            gap_percent: None,
            height_definite: false,
            horizontal: true,
            orphans: 2,
            widows: 2,
            rows: crate::fragment::ColumnRows::default(),
        },
    )
    .expect("non-finite gap should fail closed to zero");
    assert_eq!(non_finite_gap.column_gap, 0.0);
}

#[test]
fn fragment_tree_retains_break_points_until_clear() {
    let mut tree = FragmentTree::default();
    let parent = tree
        .try_push(LayoutFragment {
            node_id: 1,
            parent: None,
            fragmentainer: 0,
            rect: FragmentRect {
                x: 0.0,
                y: 0.0,
                width: 40.0,
                height: 20.0,
            },
            fragmentainer_clip: None,
            fragment_index: 0,
            fragment_count: 1,
            line_start: None,
            line_end: None,
        })
        .expect("first fragment");
    assert_eq!(parent, 0);
    let nested = tree
        .try_push(LayoutFragment {
            node_id: 2,
            parent: None,
            fragmentainer: 0,
            rect: FragmentRect {
                x: 0.0,
                y: 0.0,
                width: 20.0,
                height: 10.0,
            },
            fragmentainer_clip: None,
            fragment_index: 0,
            fragment_count: 1,
            line_start: None,
            line_end: None,
        })
        .expect("nested fragment");
    tree.reparent_roots(2, parent);
    assert_eq!(tree.fragments[nested].parent, Some(parent));
    tree.record_break(BreakToken {
        node_id: 1,
        child_index: 2,
        line_index: 0,
    });
    assert_eq!(tree.fragments.len(), 2);
    assert_eq!(tree.break_tokens.len(), 1);
    tree.clear();
    assert!(tree.fragments.is_empty());
    assert!(tree.break_tokens.is_empty());
}

#[test]
fn fragment_tree_budget_is_shared_across_nodes_and_resets_on_clear() {
    let mut tree = FragmentTree {
        limit: 2,
        ..FragmentTree::default()
    };
    let fragment = LayoutFragment {
        node_id: 1,
        parent: None,
        fragmentainer: 0,
        rect: FragmentRect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        },
        fragmentainer_clip: None,
        fragment_index: 0,
        fragment_count: 1,
        line_start: None,
        line_end: None,
    };
    assert_eq!(tree.try_push(fragment), Some(0));
    assert_eq!(
        tree.try_push(LayoutFragment {
            node_id: 2,
            ..fragment
        }),
        Some(1)
    );
    assert_eq!(
        tree.try_push(LayoutFragment {
            node_id: 3,
            ..fragment
        }),
        None
    );
    assert_eq!(tree.fragments.len(), 2);
    assert!(tree.limit_exceeded);
    tree.clear();
    assert!(!tree.limit_exceeded);
    assert_eq!(tree.try_push(fragment), Some(0));
}

#[test]
fn a_new_layout_of_a_container_retires_its_earlier_root_subtree() {
    let mut tree = FragmentTree::default();
    let fragment = |node_id, parent| LayoutFragment {
        node_id,
        parent,
        fragmentainer: 0,
        rect: FragmentRect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        },
        fragmentainer_clip: None,
        fragment_index: 0,
        fragment_count: 1,
        line_start: None,
        line_end: None,
    };
    // An earlier layout of container 7 with a paragraph 8 placed in it, and
    // a grandchild whose parent link points forward after reparenting.
    let old_root = tree.try_push(fragment(7, None)).unwrap();
    let grandchild = tree.try_push(fragment(9, None)).unwrap();
    let old_child = tree.try_push(fragment(8, Some(old_root))).unwrap();
    tree.attach_root(grandchild, old_child);
    // An unrelated record survives.
    tree.try_push(fragment(3, None)).unwrap();
    tree.retire_previous_roots(7);
    // A second call finds nothing new to retire.
    tree.retire_previous_roots(7);
    let new_root = tree.try_push(fragment(7, None)).unwrap();
    tree.try_push(fragment(8, Some(new_root))).unwrap();
    tree.finalize();
    let kept: Vec<_> = tree
        .fragments
        .iter()
        .map(|fragment| (fragment.node_id, fragment.parent))
        .collect();
    assert_eq!(kept, [(3, None), (7, None), (8, Some(1))]);
    assert!(
        tree.fragments
            .iter()
            .all(|fragment| fragment.fragment_count == 1)
    );
}

fn intrinsic_style(count: Option<usize>, width: Option<f32>) -> MulticolStyle {
    MulticolStyle {
        count,
        width,
        column_fill: raikiri_style::property::ColumnFillValue::Balance,
        gap: 10.0,
        gap_percent: Some(10.0),
        height_definite: false,
        horizontal: true,
        rtl: false,
        orphans: 1,
        widows: 1,
        rows: crate::fragment::ColumnRows::default(),
    }
}

#[test]
fn a_column_width_sets_the_widths_of_a_container_whose_count_is_auto() {
    // Blocks 100px wide in the columns and a 50px or 150px spanner, with a
    // column width of 80px or 120px. The max-content width is the column
    // width, the min-content width is the smaller of it and the content.
    let style = |width| intrinsic_style(None, Some(width));
    assert_eq!(
        style(80.0).intrinsic_inline_sizes((100.0, 100.0), (50.0, 50.0)),
        (80.0, 80.0)
    );
    assert_eq!(
        style(80.0).intrinsic_inline_sizes((100.0, 100.0), (150.0, 150.0)),
        (150.0, 150.0)
    );
    assert_eq!(
        style(120.0).intrinsic_inline_sizes((100.0, 100.0), (50.0, 50.0)),
        (100.0, 120.0)
    );
    assert_eq!(
        style(120.0).intrinsic_inline_sizes((100.0, 100.0), (150.0, 150.0)),
        (150.0, 150.0)
    );
}

#[test]
fn a_column_count_repeats_the_content_width_and_adds_the_gaps() {
    let style = intrinsic_style(Some(2), None);
    // The percentage share of the gap resolves against a width that is not
    // known yet and adds nothing.
    assert_eq!(
        style.intrinsic_inline_sizes((100.0, 100.0), (0.0, 0.0)),
        (210.0, 210.0)
    );
    assert_eq!(
        style.intrinsic_inline_sizes((20.0, 100.0), (0.0, 0.0)),
        (50.0, 210.0)
    );
    // A spanner is as wide as the container, not repeated in its columns.
    assert_eq!(
        style.intrinsic_inline_sizes((100.0, 100.0), (250.0, 250.0)),
        (250.0, 250.0)
    );
}

#[test]
fn a_column_width_with_a_count_makes_a_container_of_that_many_columns() {
    let style = intrinsic_style(Some(2), Some(110.0));
    assert_eq!(
        style.intrinsic_inline_sizes((100.0, 100.0), (0.0, 0.0)),
        (100.0, 230.0)
    );
}

mod retirement_index_tests;

thread_local! {
    static INDEX_WORK: std::cell::Cell<[usize; 4]> = const { std::cell::Cell::new([0; 4]) };
}

pub(super) fn record_index_work(kind: usize, count: usize) {
    INDEX_WORK.with(|work| {
        let mut counts = work.get();
        counts[kind] += count;
        work.set(counts);
    });
}

#[test]
fn a_column_width_with_a_count_repeats_the_larger_of_it_and_the_content() {
    // The max-content width of each column is the larger of the column width
    // and the content, and the min-content width is not repeated.
    let style = intrinsic_style(Some(3), Some(30.0));
    assert_eq!(
        style.intrinsic_inline_sizes((40.0, 640.0), (0.0, 0.0)),
        (30.0, 1940.0)
    );
    assert_eq!(
        style.intrinsic_inline_sizes((20.0, 20.0), (0.0, 0.0)),
        (20.0, 110.0)
    );
}

#[test]
fn a_column_width_caps_the_column_count_at_the_columns_that_fit() {
    let style = |count, width| MulticolStyle {
        gap_percent: None,
        ..intrinsic_style(count, width)
    };
    // Two 30px columns and their gap need 70px; 30px holds one.
    let context = FragmentationContext::resolve(30.0, None, style(Some(2), Some(30.0)))
        .expect("a positive width resolves");
    assert_eq!(context.column_count, 1);
    assert_eq!(context.column_width, 30.0);
    // A count below what fits is kept.
    let context = FragmentationContext::resolve(200.0, None, style(Some(2), Some(30.0)))
        .expect("a positive width resolves");
    assert_eq!(context.column_count, 2);
    // Neither property: one column as wide as the container.
    let context = FragmentationContext::resolve(200.0, None, style(None, None))
        .expect("a positive width resolves");
    assert_eq!(context.column_count, 1);
    assert_eq!(context.column_width, 200.0);
}
