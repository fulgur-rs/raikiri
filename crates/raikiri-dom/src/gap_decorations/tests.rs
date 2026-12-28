use super::*;
use crate::layout::test_support::{cascaded, html_body};
use crate::layout_single_page;
use raikiri_traits::PageBox;

/// The rules of a container styled `css` with `items` children, each styled
/// by its entry, laid out on one page.
fn container_rules(css: &str, items: &[&str]) -> Vec<GapRuleRect> {
    let (mut doc, body) = html_body();
    let container = doc.append_element(Some(body), "div", Some(css));
    for item in items {
        doc.append_element(Some(container), "div", Some(*item));
    }
    doc.mark_in_document_flags();
    let cascade = cascaded(&doc);
    layout_single_page(&mut doc, &cascade, PageBox::default()).unwrap();
    doc.column_rules
        .get(&container)
        .cloned()
        .unwrap_or_default()
}

fn summary(rules: &[GapRuleRect]) -> Vec<(GapAxis, [f32; 4])> {
    rules
        .iter()
        .map(|rule| {
            let rect = rule.rect;
            (rule.axis, [rect.x, rect.y, rect.width, rect.height])
        })
        .collect()
}

const GRID: &str = "display:grid;grid-template-columns:50px 50px;grid-template-rows:20px 20px;\
    gap:10px;width:110px;column-rule:2px solid red;row-rule:4px solid blue";

#[test]
fn grid_rules_run_through_the_intersections_and_row_rules_paint_last() {
    let rules = container_rules(GRID, &["", "", "", ""]);
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [54.0, 0.0, 2.0, 50.0]),
            (GapAxis::Row, [0.0, 23.0, 110.0, 4.0]),
        ]
    );
    assert!(rules[0].vertical && !rules[1].vertical);
}

#[test]
fn column_over_row_paints_the_column_rules_last() {
    let rules = container_rules(
        &format!("{GRID};rule-overlap:column-over-row"),
        &["", "", "", ""],
    );
    assert_eq!(
        rules.iter().map(|rule| rule.axis).collect::<Vec<_>>(),
        [GapAxis::Row, GapAxis::Column]
    );
}

#[test]
fn a_spanning_item_breaks_the_rule_it_covers() {
    let rules = container_rules(
        &format!("{GRID};row-rule:none"),
        &["grid-column:span 2", "", ""],
    );
    assert_eq!(
        summary(&rules),
        [(GapAxis::Column, [54.0, 30.0, 2.0, 20.0])]
    );
    // `none` still draws one rule across the whole gap.
    let rules = container_rules(
        &format!("{GRID};row-rule:none;column-rule-break:none"),
        &["grid-column:span 2", "", ""],
    );
    assert_eq!(summary(&rules), [(GapAxis::Column, [54.0, 0.0, 2.0, 50.0])]);
}

#[test]
fn intersection_breaks_split_at_every_junction() {
    let rules = container_rules(
        &format!("{GRID};row-rule:none;column-rule-break:intersection"),
        &["", "", "", ""],
    );
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [54.0, 0.0, 2.0, 20.0]),
            (GapAxis::Column, [54.0, 30.0, 2.0, 20.0]),
        ]
    );
}

#[test]
fn insets_shrink_the_segments_at_edges_and_junctions() {
    let rules = container_rules(
        &format!(
            "{GRID};row-rule:none;column-rule-break:intersection;\
             column-rule-edge-inset:5px;column-rule-interior-inset:50% 2px"
        ),
        &["", "", "", ""],
    );
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [54.0, 5.0, 2.0, 13.0]),
            (GapAxis::Column, [54.0, 35.0, 2.0, 10.0]),
        ]
    );
    // `overlap-join` reaches across half the junction and half the crossing
    // rule; a calc() inset resolves its percentage against the junction.
    let rules = container_rules(
        &format!(
            "{GRID};column-rule-break:intersection;column-rule-interior-inset:overlap-join calc(10% + 1px)"
        ),
        &["", "", "", ""],
    );
    assert_eq!(
        summary(&rules)[..2],
        [
            (GapAxis::Column, [54.0, 0.0, 2.0, 18.0]),
            (GapAxis::Column, [54.0, 23.0, 2.0, 27.0]),
        ]
    );
}

#[test]
fn visibility_items_skip_gaps_next_to_empty_cells() {
    let between = container_rules(
        &format!("{GRID};row-rule:none;column-rule-visibility-items:between"),
        &["", "", ""],
    );
    assert_eq!(
        summary(&between),
        [(GapAxis::Column, [54.0, 0.0, 2.0, 20.0])]
    );
    let around = container_rules(
        &format!("{GRID};row-rule:none;column-rule-visibility-items:around"),
        &["", "", ""],
    );
    assert_eq!(
        summary(&around),
        [(GapAxis::Column, [54.0, 0.0, 2.0, 50.0])]
    );
}

#[test]
fn right_to_left_grids_swap_the_ends_of_row_rules() {
    let rules = container_rules(
        &format!("{GRID};direction:rtl;column-rule:none;row-rule-edge-inset:10px 0"),
        &["", "", "", ""],
    );
    assert_eq!(summary(&rules), [(GapAxis::Row, [0.0, 23.0, 100.0, 4.0])]);
}

#[test]
fn flex_rules_separate_items_and_lines() {
    let rules = container_rules(
        "display:flex;flex-wrap:wrap;width:110px;gap:10px;\
         column-rule:2px solid red;row-rule:4px solid blue",
        &[
            "width:50px;height:20px",
            "width:50px;height:20px",
            "width:30px;height:10px",
        ],
    );
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [54.0, 0.0, 2.0, 20.0]),
            (GapAxis::Row, [0.0, 23.0, 110.0, 4.0]),
        ]
    );
}

#[test]
fn flex_items_inside_a_contents_child_are_the_items() {
    let (mut doc, body) = html_body();
    let container = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:flex;flex-wrap:wrap;width:110px;gap:10px;\
             column-rule:2px solid red;row-rule:4px solid blue",
        ),
    );
    let contents = doc.append_element(Some(container), "span", Some("display:contents"));
    for _ in 0..2 {
        doc.append_element(Some(contents), "div", Some("width:50px;height:20px"));
    }
    doc.append_element(Some(container), "div", Some("width:30px;height:10px"));
    doc.mark_in_document_flags();
    let cascade = cascaded(&doc);
    layout_single_page(&mut doc, &cascade, PageBox::default()).unwrap();
    assert_eq!(
        summary(&doc.column_rules[&container]),
        [
            (GapAxis::Column, [54.0, 0.0, 2.0, 20.0]),
            (GapAxis::Row, [0.0, 23.0, 110.0, 4.0]),
        ]
    );
}

#[test]
fn grid_rules_survive_a_second_layout() {
    let (mut doc, body) = html_body();
    let container = doc.append_element(Some(body), "div", Some(GRID));
    for _ in 0..4 {
        doc.append_element(Some(container), "div", Some(""));
    }
    doc.mark_in_document_flags();
    let cascade = cascaded(&doc);
    layout_single_page(&mut doc, &cascade, PageBox::default()).unwrap();
    let first = doc.column_rules[&container].clone();
    layout_single_page(&mut doc, &cascade, PageBox::default()).unwrap();
    assert_eq!(doc.column_rules.get(&container), Some(&first));
}

#[test]
fn column_flex_rules_run_across_the_main_axis() {
    let rules = container_rules(
        "display:flex;flex-direction:column;width:110px;row-gap:10px;row-rule:2px solid red",
        &["height:20px", "height:20px"],
    );
    assert_eq!(summary(&rules), [(GapAxis::Row, [0.0, 24.0, 110.0, 2.0])]);
    assert!(!rules[0].vertical);
}

#[test]
fn single_line_flex_rules_take_their_edge_insets() {
    let rules = container_rules(
        "display:flex;width:110px;height:40px;column-gap:10px;\
         column-rule:2px solid red;column-rule-edge-inset:5px 10px",
        &["width:50px", "width:50px"],
    );
    assert_eq!(summary(&rules), [(GapAxis::Column, [54.0, 5.0, 2.0, 25.0])]);
}

#[test]
fn inset_offsets_resolve_against_the_junction() {
    let calc = raikiri_style::property::CalcLengthPercentage {
        percent: 50.0,
        px: 1.0,
    };
    assert_eq!(
        inset_offset(
            ComputedLengthPercentageOrNormal::Calc(calc),
            Some(Crossing::painted(10.0, 0.0))
        ),
        6.0
    );
    assert_eq!(
        inset_offset(ComputedLengthPercentageOrNormal::Percent(50.0), None),
        0.0
    );
    assert_eq!(
        inset_offset(ComputedLengthPercentageOrNormal::Normal, None),
        0.0
    );
    assert_eq!(
        inset_offset(
            ComputedLengthPercentageOrNormal::Normal,
            Some(Crossing::painted(10.0, 4.0))
        ),
        -7.0
    );
    // A junction that no other painted segment touches is a cap: percentages
    // still resolve against it, and `overlap-join` is zero.
    let cap = Some(Crossing {
        width: 10.0,
        rule: 4.0,
        joined: false,
    });
    assert_eq!(
        inset_offset(ComputedLengthPercentageOrNormal::Normal, cap),
        0.0
    );
    assert_eq!(
        inset_offset(ComputedLengthPercentageOrNormal::Percent(50.0), cap),
        5.0
    );
}

#[test]
fn stretched_flex_lines_share_the_free_room() {
    let rules = container_rules(
        "display:flex;column-gap:10px;row-gap:10px;height:100px;width:100px;\
         column-rule:10px solid green;row-rule:10px solid green;flex-wrap:wrap",
        &[
            "width:45px",
            "width:45px",
            "width:45px;height:5px",
            "width:45px",
        ],
    );
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [45.0, 0.0, 10.0, 42.5]),
            (GapAxis::Column, [45.0, 52.5, 10.0, 47.5]),
            (GapAxis::Row, [0.0, 42.5, 100.0, 10.0]),
        ]
    );
}

#[test]
fn reversed_and_reordered_flex_items_keep_their_gaps() {
    let rules = container_rules(
        "display:flex;flex-direction:row-reverse;width:110px;height:20px;column-gap:10px;\
         column-rule:2px solid red",
        &["width:50px", "width:50px;margin-left:-20px"],
    );
    assert_eq!(summary(&rules), [(GapAxis::Column, [54.0, 0.0, 2.0, 20.0])]);
    let rules = container_rules(
        "display:flex;width:130px;height:20px;column-gap:10px;column-rule:2px solid red",
        &["width:30px;order:2", "width:30px", "width:30px;order:1"],
    );
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [34.0, 0.0, 2.0, 20.0]),
            (GapAxis::Column, [74.0, 0.0, 2.0, 20.0]),
        ]
    );
}

const BLOCK_40: &str = "display:block;height:40px";

#[test]
fn wrapped_rows_of_columns_draw_row_rules_except_beside_a_spanner() {
    let mc = "display:block;width:130px;height:200px;column-count:2;column-width:60px;column-height:40px;\
              column-wrap:wrap;column-fill:auto;gap:10px;column-rule:2px solid red;\
              row-rule:4px solid blue";
    let rules = container_rules(mc, &[BLOCK_40, BLOCK_40, BLOCK_40, BLOCK_40]);
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [64.0, 0.0, 2.0, 40.0]),
            (GapAxis::Column, [64.0, 50.0, 2.0, 40.0]),
            (GapAxis::Row, [0.0, 43.0, 130.0, 4.0]),
        ]
    );
    let rules = container_rules(
        &format!("{mc};column-rule:none"),
        &[
            BLOCK_40,
            BLOCK_40,
            "display:block;column-span:all;height:10px",
            BLOCK_40,
            BLOCK_40,
        ],
    );
    // The spanner takes the room of the first row, so its content goes on
    // in two more rows; only the gap between those two has a row rule.
    assert_eq!(summary(&rules), [(GapAxis::Row, [0.0, 93.0, 130.0, 4.0])]);
}

#[test]
fn column_rules_of_multicol_containers_take_their_edge_insets() {
    let (mut doc, body) = html_body();
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:110px;height:100px;column-count:2;column-gap:10px;column-fill:auto;\
              column-rule:2px solid red;column-rule-edge-inset:4px 10%"),
    );
    doc.append_element(Some(container), "div", Some("display:block;height:200px"));
    doc.mark_in_document_flags();
    let cascade = cascaded(&doc);
    layout_single_page(&mut doc, &cascade, PageBox::default()).unwrap();
    assert_eq!(
        summary(&doc.column_rules[&container]),
        [(GapAxis::Column, [54.0, 4.0, 2.0, 96.0])]
    );
}

#[test]
fn packed_flex_lines_keep_their_own_extent() {
    let rules = container_rules(
        "display:flex;flex-wrap:wrap;align-content:start;width:110px;height:100px;\
         gap:10px;row-rule:4px solid blue",
        &["width:60px;height:20px", "width:60px;height:30px"],
    );
    // Only row rules: the gap between the items of a line has none.
    assert_eq!(summary(&rules), [(GapAxis::Row, [0.0, 23.0, 110.0, 4.0])]);
}

#[test]
fn reversed_wrapping_flex_items_start_lines_from_the_right() {
    let rules = container_rules(
        "display:flex;flex-direction:row-reverse;flex-wrap:wrap;align-content:start;\
         width:110px;gap:10px;column-rule:2px solid red;row-rule:4px solid blue",
        &[
            "width:50px;height:20px",
            "width:50px;height:20px",
            "width:50px;height:20px",
        ],
    );
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [54.0, 0.0, 2.0, 20.0]),
            (GapAxis::Row, [0.0, 23.0, 110.0, 4.0]),
        ]
    );
}

#[test]
fn a_relative_offset_moves_neither_the_item_gaps_nor_the_lines() {
    let rules = container_rules(
        "display:flex;flex-wrap:wrap;width:110px;height:20px;gap:10px;column-rule:2px solid red",
        &[
            "width:50px",
            "width:50px;position:relative;left:-20px;top:5%",
        ],
    );
    assert_eq!(summary(&rules), [(GapAxis::Column, [54.0, 0.0, 2.0, 20.0])]);
}

/// The row rule of a wrapping 110px by 100px flex container with four
/// 50px by 10px items, the second styled `second`.
fn stretched_row_rule(container: &str, second: &str) -> Vec<(GapAxis, [f32; 4])> {
    let item = "width:50px;height:10px";
    summary(&container_rules(
        &format!(
            "display:flex;flex-wrap:wrap;width:110px;height:100px;gap:10px;\
             row-rule:4px solid blue;{container}"
        ),
        &[item, &format!("{item};{second}"), item, item],
    ))
}

#[test]
fn stretched_lines_end_where_their_aligned_items_say() {
    // The first line is 0-45 and the second 55-100, so the row gap is
    // centered at 50 whichever edge the items show.
    let centered = [(GapAxis::Row, [0.0, 48.0, 110.0, 4.0])];
    for (container, second) in [
        ("align-items:flex-start", "align-self:flex-end"),
        ("align-items:start", "align-self:end"),
        ("", "align-self:flex-end"),
        (
            "flex-wrap:wrap-reverse;align-items:flex-start",
            "align-self:flex-end",
        ),
    ] {
        assert_eq!(
            stretched_row_rule(container, second),
            centered,
            "{container} {second}"
        );
    }
    // Items centered or with an auto margin show no edge, which leaves
    // the estimate from the share of free room.
    for second in ["align-self:center", "margin-top:auto"] {
        let rules = stretched_row_rule("align-items:center", second);
        assert_eq!(rules.len(), 1, "{second}");
    }
    // `start` does not follow the flex-relative edges `wrap-reverse` flips.
    assert_eq!(
        stretched_row_rule("flex-wrap:wrap-reverse;align-items:start", "align-self:end").len(),
        1
    );
}

#[test]
fn a_generated_flex_item_takes_part_in_the_gaps() {
    let (mut doc, body) = html_body();
    let style = doc.append_element(Some(body), "style", Some("display:none"));
    doc.append_text(
        style,
        "body > div { display: flex; flex-wrap: wrap; width: 110px; gap: 10px; \
                      column-rule: 2px solid red } \
         body > div::before { content: ''; display: block; width: 50px; height: 20px }",
    );
    let flex = doc.append_element(Some(body), "div", None::<&str>);
    doc.append_element(Some(flex), "div", Some("width:50px;height:20px"));
    doc.mark_in_document_flags();
    let cascade = cascaded(&doc);
    layout_single_page(&mut doc, &cascade, PageBox::default()).unwrap();
    assert_eq!(
        summary(&doc.column_rules[&flex]),
        [(GapAxis::Column, [54.0, 0.0, 2.0, 20.0])]
    );
}

#[test]
fn vertical_grids_turn_their_rules_onto_physical_axes() {
    let grid = |mode: &str| {
        summary(&container_rules(
            &format!(
                "display:grid;writing-mode:{mode};grid-template-columns:50px;\
                 grid-template-rows:20px 30px;gap:10px;\
                 column-rule:2px solid red;row-rule:4px solid blue"
            ),
            &["", ""],
        ))
    };
    // The rows stack along x and their gap holds a vertical row rule; the
    // single column makes no column gap.
    assert_eq!(
        grid("vertical-lr"),
        [(GapAxis::Row, [23.0, 0.0, 4.0, 50.0])]
    );
    assert_eq!(
        grid("vertical-rl"),
        [(GapAxis::Row, [33.0, 0.0, 4.0, 50.0])]
    );
    let columns = summary(&container_rules(
        "display:grid;writing-mode:vertical-lr;grid-template-columns:50px 50px;\
         grid-template-rows:20px;gap:10px;column-rule:2px solid red",
        &["", ""],
    ));
    assert_eq!(columns, [(GapAxis::Column, [0.0, 54.0, 20.0, 2.0])]);
}

#[test]
fn a_grid_too_large_for_the_work_left_draws_no_rules() {
    let rules = container_rules(
        "display:grid;grid-template-columns:repeat(400, 1px);\
         grid-template-rows:repeat(400, 1px);column-rule:1px solid red",
        &[""],
    );
    assert!(rules.is_empty());
}

#[test]
fn vertical_flex_containers_keep_their_logical_rules() {
    let flex = |css: &str| {
        summary(&container_rules(
            &format!(
                "display:flex;width:20px;height:110px;gap:10px;\
                 column-rule:2px solid red;row-rule:4px solid blue;{css}"
            ),
            &["width:20px;height:50px", "width:20px;height:50px"],
        ))
    };
    // The main axis of a row runs down the page; the gap between its items
    // is still a column gap.
    assert_eq!(
        flex("writing-mode:vertical-lr"),
        [(GapAxis::Column, [0.0, 54.0, 20.0, 2.0])]
    );
    assert_eq!(
        flex("writing-mode:vertical-rl"),
        [(GapAxis::Column, [0.0, 54.0, 20.0, 2.0])]
    );
    // Wrapped lines of a vertical row stack along x, from the right in
    // vertical-rl, and their gap holds a row rule.
    let lines = |mode: &str| {
        summary(&container_rules(
            &format!(
                "display:flex;flex-wrap:wrap;writing-mode:{mode};width:50px;height:50px;\
                 gap:10px;row-rule:4px solid blue"
            ),
            &["width:20px;height:50px", "width:20px;height:50px"],
        ))
    };
    assert_eq!(
        lines("vertical-lr"),
        [(GapAxis::Row, [23.0, 0.0, 4.0, 50.0])]
    );
    assert_eq!(
        lines("vertical-rl"),
        [(GapAxis::Row, [23.0, 0.0, 4.0, 50.0])]
    );
}

#[test]
fn collapsed_auto_fit_tracks_leave_no_gaps() {
    let rules = summary(&container_rules(
        "display:grid;width:170px;grid-template-columns:repeat(auto-fit, 50px);\
         gap:10px;column-rule:2px solid red",
        &["height:20px"],
    ));
    assert_eq!(rules, []);
    let rules = summary(&container_rules(
        "display:grid;width:170px;grid-template-columns:repeat(auto-fit, 50px);\
         gap:10px;column-rule:2px solid red",
        &["height:20px", "height:20px"],
    ));
    assert_eq!(rules, [(GapAxis::Column, [54.0, 0.0, 2.0, 20.0])]);
}

#[test]
fn multicol_column_rules_follow_their_visibility() {
    let columns = |visibility: &str| {
        summary(&container_rules(
            &format!(
                "display:block;width:170px;height:40px;column-count:3;column-gap:10px;\
                 column-fill:auto;column-rule:2px solid red;\
                 column-rule-visibility-items:{visibility}"
            ),
            &[BLOCK_40],
        ))
    };
    assert_eq!(columns("normal"), []);
    assert_eq!(columns("between"), []);
    assert_eq!(
        columns("around"),
        [(GapAxis::Column, [54.0, 0.0, 2.0, 40.0])]
    );
    assert_eq!(
        columns("all"),
        [
            (GapAxis::Column, [54.0, 0.0, 2.0, 40.0]),
            (GapAxis::Column, [114.0, 0.0, 2.0, 40.0]),
        ]
    );
    // Rows of columns keep every gap and show those their visibility asks
    // for; the second row holds one column of content.
    let rows = |visibility: &str| {
        summary(&container_rules(
            &format!(
                "display:block;width:130px;height:200px;column-count:2;column-width:60px;\
                 column-height:40px;column-wrap:wrap;column-fill:auto;gap:10px;\
                 column-rule:2px solid red;column-rule-visibility-items:{visibility}"
            ),
            &[BLOCK_40, BLOCK_40, BLOCK_40],
        ))
    };
    assert_eq!(rows("normal"), [(GapAxis::Column, [64.0, 0.0, 2.0, 40.0])]);
    assert_eq!(
        rows("around"),
        [
            (GapAxis::Column, [64.0, 0.0, 2.0, 40.0]),
            (GapAxis::Column, [64.0, 50.0, 2.0, 40.0]),
        ]
    );
}

#[test]
fn rows_of_columns_meet_at_junctions() {
    let rows = |css: &str| {
        summary(&container_rules(
            &format!(
                "display:block;width:130px;height:200px;column-count:2;column-width:60px;\
                 column-height:40px;column-wrap:wrap;column-fill:auto;gap:10px;\
                 column-rule:2px solid red;row-rule:4px solid blue;{css}"
            ),
            &[BLOCK_40, BLOCK_40, BLOCK_40, BLOCK_40],
        ))
    };
    // `normal` breaks the column rules at the gap between the rows, where
    // their interior insets apply; the row rule runs across the row gap.
    assert_eq!(
        rows("column-rule-interior-inset:5px"),
        [
            (GapAxis::Column, [64.0, 0.0, 2.0, 35.0]),
            (GapAxis::Column, [64.0, 55.0, 2.0, 35.0]),
            (GapAxis::Row, [0.0, 43.0, 130.0, 4.0]),
        ]
    );
    // `none` joins them across it.
    assert_eq!(
        rows("column-rule-break:none")[0],
        (GapAxis::Column, [64.0, 0.0, 2.0, 90.0])
    );
    // A row rule broken at intersections stops at the gaps between columns.
    assert_eq!(
        rows("row-rule-break:intersection;row-rule-inset:0")[2..],
        [
            (GapAxis::Row, [0.0, 43.0, 60.0, 4.0]),
            (GapAxis::Row, [70.0, 43.0, 60.0, 4.0]),
        ]
    );
}

#[test]
fn only_adjacent_rows_of_columns_join_their_gaps() {
    use crate::node::RowColumnGap;
    let (mut doc, body) = html_body();
    let element = doc.append_element(
        Some(body),
        "div",
        Some("column-rule:2px solid red;row-rule:4px solid blue;column-rule-break:none"),
    );
    doc.mark_in_document_flags();
    let cascade = cascaded(&doc);
    let values = &cascade.computed[element];
    let gap = |middle: f32, top: f32| RowColumnGap {
        middle,
        top,
        length: 40.0,
        fragmentainer: 0,
        occupied: (true, true),
        columns: [(middle - 35.0, middle - 5.0), (middle + 5.0, middle + 35.0)],
    };
    // The first and third rows overflow into a gap at x=105 that the second
    // row lacks, so the rules there do not join across it.
    let gaps = [
        gap(35.0, 0.0),
        gap(105.0, 0.0),
        gap(35.0, 50.0),
        gap(35.0, 100.0),
        gap(105.0, 100.0),
    ];
    let rules = summary(&multicol_rows_rules(
        values,
        gaps.iter(),
        &[(45.0, 0), (95.0, 0), (160.0, 0)],
        (0.0, 70.0),
    ));
    assert_eq!(
        rules,
        [
            (GapAxis::Column, [104.0, 0.0, 2.0, 40.0]),
            (GapAxis::Column, [34.0, 0.0, 2.0, 140.0]),
            (GapAxis::Column, [104.0, 100.0, 2.0, 40.0]),
            // The row rules cross the columns of the rows on either side.
            (GapAxis::Row, [0.0, 43.0, 140.0, 4.0]),
            (GapAxis::Row, [0.0, 93.0, 140.0, 4.0]),
            // A gap between rows of one column crosses none and spans the
            // content box.
            (GapAxis::Row, [0.0, 158.0, 70.0, 4.0]),
        ]
    );
    // A gap of the row above that comes before the gaps of the row below
    // ends above them.
    let gaps = [gap(35.0, 0.0), gap(105.0, 0.0), gap(105.0, 50.0)];
    let rules = summary(&multicol_rows_rules(
        values,
        gaps.iter(),
        &[(45.0, 0)],
        (0.0, 140.0),
    ));
    assert_eq!(
        rules[..2],
        [
            (GapAxis::Column, [34.0, 0.0, 2.0, 40.0]),
            (GapAxis::Column, [104.0, 0.0, 2.0, 90.0]),
        ]
    );
}

#[test]
fn grid_gaps_take_their_values_from_the_lists_in_order() {
    let grid = "display:grid;grid-template-columns:20px 20px 20px 20px;grid-template-rows:20px;\
                column-gap:10px;width:110px;column-rule-width:2px, 4px, 6px;\
                column-rule-style:solid, none, repeat(auto, dotted);\
                column-rule-color:red, repeat(auto, blue)";
    let rules = container_rules(grid, &["", "", "", ""]);
    // The second gap's style is `none`, so it has no rule.
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [24.0, 0.0, 2.0, 20.0]),
            (GapAxis::Column, [82.0, 0.0, 6.0, 20.0]),
        ]
    );
    assert_eq!(
        rules.iter().map(|rule| rule.gap).collect::<Vec<_>>(),
        [GapIndex::new(0, 3, false), GapIndex::new(2, 3, false)]
    );
    let (container, _) = doc_values(grid);
    assert_eq!(
        rule_style_color(&container, GapAxis::Column, rules[1].gap),
        (
            BorderStyle::Dotted,
            BorderColor::Resolved(raikiri_style::property::CssColor {
                r: 0,
                g: 0,
                b: 255,
                a: 255
            })
        )
    );
    // Right to left, the first gap is the rightmost.
    let rules = container_rules(&format!("{grid};direction:rtl"), &["", "", "", ""]);
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [22.0, 0.0, 6.0, 20.0]),
            (GapAxis::Column, [84.0, 0.0, 2.0, 20.0]),
        ]
    );
}

/// The computed values of a container styled `css`, and its id.
fn doc_values(css: &str) -> (raikiri_style::ComputedValues, usize) {
    let (mut doc, body) = html_body();
    let container = doc.append_element(Some(body), "div", Some(css));
    doc.mark_in_document_flags();
    let cascade = cascaded(&doc);
    (cascade.computed[container].clone(), container)
}

#[test]
fn flex_gaps_count_the_items_of_each_line_and_the_lines() {
    let rules = container_rules(
        "display:flex;flex-wrap:wrap;width:80px;gap:10px;column-rule-style:solid;\
         column-rule-width:2px, 4px;row-rule-style:solid;row-rule-width:1px, 3px",
        &[
            "width:20px;height:10px",
            "width:20px;height:10px",
            "width:20px;height:10px",
            "width:20px;height:10px",
            "width:20px;height:10px",
            "width:20px;height:10px",
        ],
    );
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [24.0, 0.0, 2.0, 10.0]),
            (GapAxis::Column, [53.0, 0.0, 4.0, 10.0]),
            (GapAxis::Column, [24.0, 20.0, 2.0, 10.0]),
            (GapAxis::Column, [53.0, 20.0, 4.0, 10.0]),
            (GapAxis::Row, [0.0, 14.5, 80.0, 1.0]),
        ]
    );
}

#[test]
fn multicol_gaps_take_their_values_from_the_lists() {
    let columns = |extra: &str| {
        summary(&container_rules(
            &format!(
                "display:block;width:170px;height:40px;column-count:3;column-gap:10px;\
                 column-fill:auto;column-rule-style:solid;column-rule-width:2px, 4px;{extra}"
            ),
            &[BLOCK_40, BLOCK_40, BLOCK_40],
        ))
    };
    assert_eq!(
        columns(""),
        [
            (GapAxis::Column, [54.0, 0.0, 2.0, 40.0]),
            (GapAxis::Column, [113.0, 0.0, 4.0, 40.0]),
        ]
    );
    assert_eq!(
        columns("column-rule-style:none, solid"),
        [(GapAxis::Column, [113.0, 0.0, 4.0, 40.0])]
    );
    // Rows of columns number the gaps of each row, and the gaps between
    // rows.
    let rows = summary(&container_rules(
        "display:block;width:130px;height:200px;column-count:2;column-width:60px;\
         column-height:40px;column-wrap:wrap;column-fill:auto;gap:10px;\
         column-rule:2px solid red;row-rule-style:solid;row-rule-width:4px, 2px",
        &[BLOCK_40, BLOCK_40, BLOCK_40, BLOCK_40, BLOCK_40, BLOCK_40],
    ));
    assert_eq!(
        rows,
        [
            (GapAxis::Column, [64.0, 0.0, 2.0, 40.0]),
            (GapAxis::Column, [64.0, 50.0, 2.0, 40.0]),
            (GapAxis::Column, [64.0, 100.0, 2.0, 40.0]),
            (GapAxis::Row, [0.0, 43.0, 130.0, 4.0]),
            (GapAxis::Row, [0.0, 94.0, 130.0, 2.0]),
        ]
    );
}

#[test]
fn vertical_multicol_gaps_take_their_values_from_the_lists() {
    let rules = container_rules(
        "display:block;writing-mode:vertical-rl;width:40px;height:170px;column-count:3;\
         column-gap:10px;column-fill:auto;column-rule-style:solid;column-rule-width:2px, 4px",
        &["display:block;width:120px", "display:block;width:120px"],
    );
    // The content runs on into overflow columns, whose gaps the row counts.
    let count = rules.len();
    assert_eq!(
        rules.iter().map(|rule| rule.gap).collect::<Vec<_>>(),
        (0..count)
            .map(|index| GapIndex::new(index, count, false))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        summary(&rules)[..2]
            .iter()
            .map(|(_, rect)| rect[3])
            .collect::<Vec<_>>(),
        [2.0, 4.0]
    );
}

#[test]
fn a_zero_first_width_leaves_the_later_multicol_rules() {
    assert_eq!(
        summary(&container_rules(
            "display:block;width:170px;height:40px;column-count:3;column-gap:10px;\
             column-fill:auto;column-rule-style:solid;column-rule-width:0px, 4px",
            &[BLOCK_40, BLOCK_40, BLOCK_40],
        )),
        [(GapAxis::Column, [113.0, 0.0, 4.0, 40.0])]
    );
}

#[test]
fn overlap_join_reaches_past_the_rule_of_each_junction() {
    let rules = container_rules(
        "display:grid;grid-template-columns:20px 20px;grid-template-rows:20px 20px 20px;\
         gap:10px;width:50px;column-rule:2px solid red;row-rule-style:solid;\
         row-rule-width:2px, 6px;column-rule-break:intersection;\
         column-rule-inset:overlap-join",
        &["", "", "", "", "", ""],
    );
    // Each end reaches half of its 10px junction and half of the row rule
    // that crosses there: 2px at the first gap, 6px at the second.
    assert_eq!(
        summary(&rules)[..3],
        [
            (GapAxis::Column, [24.0, 0.0, 2.0, 26.0]),
            (GapAxis::Column, [24.0, 24.0, 2.0, 34.0]),
            (GapAxis::Column, [24.0, 52.0, 2.0, 28.0]),
        ]
    );
}

#[test]
fn ends_at_junctions_without_a_painted_crossing_are_caps() {
    // The third row is empty, so `between` paints no row rule below the
    // second row: the column rule ends flush with it, taking the edge inset
    // there, while it still reaches across the first row gap.
    let rules = container_rules(
        "display:grid;grid-template-columns:20px 20px;grid-template-rows:20px 20px 20px;\
         gap:10px;width:50px;height:80px;rule:2px solid red;rule-visibility-items:between;\
         rule-interior-inset:overlap-join",
        &["", "", "", ""],
    );
    let columns: Vec<_> = summary(&rules)
        .into_iter()
        .filter(|(axis, _)| *axis == GapAxis::Column)
        .collect();
    assert_eq!(columns, [(GapAxis::Column, [24.0, 0.0, 2.0, 50.0])]);
    // An edge inset applies at the cap.
    let rules = container_rules(
        "display:grid;grid-template-columns:20px 20px;grid-template-rows:20px 20px 20px;\
         gap:10px;width:50px;height:80px;rule:2px solid red;rule-visibility-items:between;\
         column-rule-edge-inset:3px;column-rule-interior-inset:overlap-join",
        &["", "", "", ""],
    );
    let columns: Vec<_> = summary(&rules)
        .into_iter()
        .filter(|(axis, _)| *axis == GapAxis::Column)
        .collect();
    assert_eq!(columns, [(GapAxis::Column, [24.0, 3.0, 2.0, 44.0])]);
}

#[test]
fn unbroken_rules_over_spanning_items_still_join_junctions() {
    // The column rule runs over the item spanning both columns, so the row
    // rule below that item joins it.
    let rules = container_rules(
        "display:grid;grid-template-columns:20px 20px;grid-template-rows:20px 20px;\
         gap:10px;width:50px;rule:2px solid red;rule-visibility-items:between;\
         column-rule-break:none;row-rule-interior-inset:overlap-join",
        &["grid-column:1 / 3", ""],
    );
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [24.0, 0.0, 2.0, 20.0]),
            (GapAxis::Row, [0.0, 24.0, 26.0, 2.0]),
        ]
    );
}

#[test]
fn rules_reach_only_the_middle_of_junctions_without_a_crossing_rule() {
    // No column rule paints at the junction where the row rule breaks, so
    // each piece reaches only half of it.
    let rules = container_rules(
        "display:grid;grid-template-columns:20px 20px;grid-template-rows:20px 20px;\
         gap:10px;width:50px;row-rule:2px solid red;row-rule-break:intersection;\
         row-rule-inset:overlap-join;column-rule:2px solid red;\
         column-rule-visibility-items:between",
        &["", "grid-column:2;grid-row:2"],
    );
    let rows: Vec<_> = summary(&rules)
        .into_iter()
        .filter(|(axis, _)| *axis == GapAxis::Row)
        .collect();
    assert_eq!(
        rows,
        [
            (GapAxis::Row, [0.0, 24.0, 25.0, 2.0]),
            (GapAxis::Row, [25.0, 24.0, 25.0, 2.0]),
        ]
    );
}

#[test]
fn rules_between_flex_lines_meet_in_the_middle_of_junctions() {
    // The gaps between items abut the gap between the lines, so the pieces
    // of its rule reach only to the middle of each junction.
    let rules = container_rules(
        "display:flex;flex-wrap:wrap;width:110px;gap:10px;align-content:start;\
         rule:4px solid red;rule-break:intersection;rule-inset:overlap-join",
        &[
            "width:50px;height:20px",
            "width:50px;height:20px",
            "width:30px;height:20px",
        ],
    );
    let rows: Vec<_> = summary(&rules)
        .into_iter()
        .filter(|(axis, _)| *axis == GapAxis::Row)
        .collect();
    assert_eq!(
        rows,
        [
            (GapAxis::Row, [0.0, 23.0, 55.0, 4.0]),
            (GapAxis::Row, [55.0, 23.0, 55.0, 4.0]),
        ]
    );
}

#[test]
fn flex_item_gaps_take_their_values_across_the_lines() {
    let items = ["width:50px;height:20px"; 4];
    for (wrap, widths) in [("wrap", [2.0, 4.0]), ("wrap-reverse", [4.0, 2.0])] {
        let rules = container_rules(
            &format!(
                "display:flex;flex-wrap:{wrap};width:110px;gap:10px;align-content:start;\
                 column-rule-style:solid;column-rule-width:2px, 4px"
            ),
            &items,
        );
        let mut columns: Vec<_> = summary(&rules)
            .into_iter()
            .filter(|(axis, _)| *axis == GapAxis::Column)
            .map(|(_, rect)| (rect[1], rect[2]))
            .collect();
        columns.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(
            columns.iter().map(|&(_, width)| width).collect::<Vec<_>>(),
            widths,
            "{wrap}"
        );
        assert!(rules.iter().all(|rule| rule.gap.count == 2), "{wrap}");
    }
}

#[test]
fn zero_sized_tracks_outside_auto_fit_keep_their_gutters() {
    let rules = container_rules(
        "display:grid;grid-template-columns:50px 0px 50px;grid-template-rows:20px;gap:0;\
         width:100px;column-rule:2px solid red",
        &["", "", ""],
    );
    assert_eq!(
        summary(&rules),
        [
            (GapAxis::Column, [49.0, 0.0, 2.0, 20.0]),
            (GapAxis::Column, [49.0, 0.0, 2.0, 20.0]),
        ]
    );
    assert!(rules.iter().all(|rule| rule.gap.count == 2));
}
