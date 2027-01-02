use super::*;

fn element(tag: &str) -> Node {
    Node::new_element(tag.into(), None)
}

fn arena() -> NodeArena {
    let mut arena = NodeArena::from(vec![element("a"), element("b")]);
    arena.set_anonymous_cells(vec![element("cell")]);
    arena
}

#[test]
fn keys_past_the_source_nodes_name_anonymous_cells() {
    let arena = arena();
    assert_eq!(arena.box_key(1), Some(BoxKey::Source(1)));
    assert_eq!(arena.box_key(2), Some(BoxKey::AnonymousCell(0)));
    assert_eq!(arena.box_key(3), None);
    assert_eq!(arena.anonymous_cell_key(0), 2);
    assert!(arena.is_anonymous_cell(2));
    assert!(!arena.is_anonymous_cell(1));
    assert!(!arena.is_anonymous_cell(3));
}

#[test]
fn indexing_resolves_both_kinds_while_the_dom_sees_source_nodes_only() {
    let mut arena = arena();
    assert_eq!(arena[0].tag_name(), Some("a"));
    assert_eq!(arena[2].tag_name(), Some("cell"));
    assert_eq!(arena.layout_node(2).and_then(Node::tag_name), Some("cell"));
    assert!(arena.layout_node(3).is_none());
    arena[2].children.push(1);
    assert_eq!(arena.anonymous_cells()[0].children, vec![1]);
    arena[1].children.push(0);
    assert_eq!(arena.len(), 2);
    assert!(arena.get(2).is_none());
    assert_eq!((&arena).into_iter().count(), 2);
    assert_eq!((&mut arena).into_iter().count(), 2);
    assert_eq!(
        arena
            .iter()
            .filter(|node| !node.children.is_empty())
            .count(),
        1
    );
}

#[test]
#[should_panic]
fn indexing_past_every_node_panics() {
    let arena = arena();
    let _ = &arena[3];
}

#[test]
#[should_panic]
fn mutable_indexing_past_every_node_panics() {
    let mut arena = arena();
    arena[3].children.clear();
}

#[test]
fn a_layout_pass_reaches_every_node_and_keys_are_fixed_when_cells_are_set() {
    let mut arena: NodeArena = [element("a")].into_iter().collect();
    arena.set_anonymous_cells(vec![element("cell")]);
    assert_eq!(arena.anonymous_cell_key(0), 1);
    assert_eq!(arena.layout_nodes_mut().count(), 2);
    arena.push(element("b"));
    assert_eq!(arena.anonymous_cell_key(0), 1);
    assert_eq!(arena.box_key(1), Some(BoxKey::Source(1)));
    arena.set_anonymous_cells(vec![element("cell")]);
    assert_eq!(arena.anonymous_cell_key(0), 2);
    assert_eq!(arena.box_key(2), Some(BoxKey::AnonymousCell(0)));
}

#[test]
fn retained_layout_iteration_includes_anonymous_boxes_and_page_root() {
    let mut arena = arena();
    arena.set_anonymous_tables(vec![element("table")]);
    arena.set_initial_containing_block(element("root"));
    let tags: Vec<_> = arena.layout_nodes().filter_map(Node::tag_name).collect();
    assert_eq!(tags, ["a", "b", "table", "cell", "root"]);
    assert_eq!(arena.iter().count(), 2);
}

fn grid_gaps(rtl: bool) -> crate::gap_decorations::GapLayout {
    crate::gap_decorations::GapLayout::Grid {
        columns: vec![(0., 10.)],
        rows: Vec::new(),
        items: Vec::new(),
        rtl,
        vertical: None,
    }
}

#[test]
fn sparse_placements_follow_box_kind_across_replacements_and_clone() {
    let mut nodes = arena();
    nodes.set_anonymous_tables(vec![element("table")]);
    let icb = nodes.set_initial_containing_block(element("icb"));
    let table = nodes.anonymous_table_key(0);
    let cell = nodes.anonymous_cell_key(0);
    for id in [0, table, cell, icb] {
        assert!(nodes.column_results(id).row_column_gaps.is_none());
        assert!(nodes.existing_column_results_mut(id).is_none());
        nodes.column_results_mut(id).row_column_gaps = Some(Vec::new());
        nodes
            .existing_column_results_mut(id)
            .unwrap()
            .column_row_gaps
            .push((1.0, 0));
        nodes.set_gap_layout(id, Some(grid_gaps(false)));
        nodes.set_gap_layout(id, Some(grid_gaps(true)));
    }
    let mut copy = nodes.clone();
    copy.clear_source_column_results();
    copy.clear_source_gap_layouts();
    assert!(copy.existing_column_results_mut(0).is_none());
    assert!(copy.gap_layout(0).is_none());
    assert_eq!(nodes.gap_layout(0), Some(&grid_gaps(true)));
    assert!(nodes.column_results(0).row_column_gaps.is_some());
    assert!(!nodes[0].has_box_state());
    copy.set_anonymous_tables(vec![element("table"), element("table")]);
    let moved = copy.anonymous_cell_key(0);
    assert_ne!(moved, cell);
    for id in [table, cell] {
        assert!(copy.existing_column_results_mut(id).is_none());
        assert!(copy.gap_layout(id).is_none());
    }
    for id in [moved, icb] {
        assert_eq!(copy.gap_layout(id), Some(&grid_gaps(true)));
        assert_eq!(copy.column_results(id).column_row_gaps, [(1.0, 0)]);
    }
    copy.set_anonymous_cells(vec![element("replacement")]);
    assert!(copy.existing_column_results_mut(moved).is_none());
    assert!(copy.gap_layout(moved).is_none());
    assert!(copy.gap_layout(icb).is_some());
    copy.set_initial_containing_block(element("next"));
    assert!(copy.gap_layout(icb).is_none());
    assert!(copy.existing_column_results_mut(icb).is_none());
    nodes.clear_gap_layouts();
    assert!(nodes.layout_keys().all(|id| nodes.gap_layout(id).is_none()));
}

#[test]
fn clearing_absent_column_results_never_creates_a_record() {
    let mut nodes = arena();
    nodes.set_multicol_style(0, None);
    nodes.clear_column_groups(0);
    nodes.clear_column_groups_and_rows(0);
    nodes.set_gap_layout(0, None);
    assert!(!nodes[0].has_box_state());
    assert!(nodes.existing_column_results_mut(0).is_none());
    assert!(nodes.gap_layout(0).is_none());
    assert!(nodes.multicol_style(0).is_none());
}

#[test]
fn removing_grid_rules_preserves_other_grids_and_allows_reinsertion() {
    let mut nodes = arena();
    nodes.set_gap_layout(0, Some(grid_gaps(false)));
    nodes.set_gap_layout(1, Some(grid_gaps(true)));
    nodes.set_gap_layout(0, None);
    assert!(nodes.gap_layout(0).is_none());
    assert_eq!(nodes.gap_layout(1), Some(&grid_gaps(true)));
    nodes.set_gap_layout(0, Some(grid_gaps(true)));
    assert_eq!(nodes.gap_layout(0), Some(&grid_gaps(true)));
    nodes.set_gap_layout(1, None);
    nodes.set_gap_layout(0, None);
    assert!(nodes.gap_layout(0).is_none());
    assert!(nodes.gap_layout(1).is_none());
}
