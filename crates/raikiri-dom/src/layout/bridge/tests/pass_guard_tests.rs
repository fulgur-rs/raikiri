use crate::Document;
use crate::layout::test_support::{cascaded, html_body, page_box_800x600, with_ahem};
use raikiri_style::property::WritingMode;
use raikiri_style::{Origin, PseudoElem, build_rule_tree, cascade};
use std::fmt::Write;

fn layout(doc: &mut Document) -> String {
    let cascade = cascaded(doc);
    crate::layout_single_page(doc, &cascade, page_box_800x600()).unwrap();
    let mut out = String::new();
    for key in doc.nodes.layout_keys() {
        let n = &doc.nodes[key];
        let columns = doc.nodes.column_results(key);
        writeln!(
            out,
            "{:?} {:?} {:?} {:?} {:?}",
            n.layout,
            n.display(),
            n.child_projection().order_modified_children,
            n.child_projection().grid_item_rows,
            n.child_projection().grid_item_row_starts
        )
        .unwrap();
        writeln!(
            out,
            "{:?} {:?} {} {} {} {:?} {:?} {:?} {:?} {:?}",
            n.authored_writing_mode,
            n.used_writing_mode,
            n.under_vertical_writing,
            n.central_baseline,
            n.multicol_flow,
            columns.multicol_groups,
            columns.multicol_rows,
            columns.vertical_column_gaps,
            columns.row_column_gaps,
            columns.column_row_gaps
        )
        .unwrap();
        for line in n.ifc_lines().unwrap_or_default() {
            writeln!(
                out,
                "{:?} {} {} {} {:?}",
                line.text_range(),
                line.inline_size().to_bits(),
                line.block_offset().to_bits(),
                line.block_size().to_bits(),
                line.break_reason()
            )
            .unwrap();
        }
    }
    out
}

// Exercise both the transition and the next pass without the feature.
fn edits(
    styles: &[&str],
    build: impl Fn(&mut Document, usize, &str) -> usize,
    check: impl Fn(&Document, usize, usize),
) {
    let fresh = |style: &str| {
        let (mut doc, body) = html_body();
        with_ahem(&mut doc);
        let id = build(&mut doc, body, style);
        (doc, id)
    };
    let (mut doc, id) = fresh(styles[0]);
    for (step, &style) in styles.iter().enumerate() {
        if step > 0 {
            doc.set_element_inline_style(id, Some(style.into()));
        }
        let expected = layout(&mut fresh(style).0);
        assert_eq!(layout(&mut doc), expected, "step {step}");
        check(&doc, id, step);
        assert_eq!(layout(&mut doc), expected, "repeat {step}");
    }
}

#[test]
fn horizontal_edits_restore_inheritance_and_explicit_horizontal_modes() {
    let vertical = "display:block;writing-mode:vertical-rl;height:100px";
    edits(
        &[
            vertical,
            "display:block;writing-mode:horizontal-tb",
            "display:block",
            vertical,
        ],
        |doc, body, css| {
            let id = doc.append_element(Some(body), "div", Some(css));
            let child = doc.append_element(Some(id), "div", Some("display:block"));
            doc.append_text(child, "alpha beta");
            id
        },
        |doc, id, step| {
            let mode = match step {
                1 => Some(WritingMode::HorizontalTb),
                2 => None,
                _ => Some(WritingMode::VerticalRl),
            };
            assert_eq!(doc.nodes[id].authored_writing_mode, mode);
            let child = doc.nodes[id].children[0];
            let text = &doc.nodes[doc.nodes[child].children[0]];
            assert_eq!(
                text.used_writing_mode,
                mode.unwrap_or(WritingMode::HorizontalTb)
            );
            assert_eq!(text.under_vertical_writing, matches!(step, 0 | 3));
        },
    );
}

#[test]
fn horizontal_principal_does_not_hide_the_roots_own_vertical_mode() {
    let (mut doc, body) = html_body();
    let html = doc.parent_of(body).unwrap();
    doc.set_element_inline_style(html, Some("display:block;writing-mode:vertical-lr".into()));
    doc.set_element_inline_style(
        body,
        Some("display:block;writing-mode:horizontal-tb".into()),
    );
    let sibling = doc.append_element(Some(html), "div", Some("display:block"));
    let cascade = cascaded(&doc);
    assert_eq!(
        cascade.root_element_own_writing_mode(),
        Some(WritingMode::VerticalLr)
    );
    crate::layout::apply_computed_to_style(&mut doc, &cascade).unwrap();
    assert_eq!(doc.nodes[html].used_writing_mode, WritingMode::HorizontalTb);
    assert_eq!(
        doc.nodes[sibling].used_writing_mode,
        WritingMode::VerticalLr
    );
}

#[test]
fn removing_columns_clears_groups_and_flow_even_with_a_spanner_left() {
    let columns = "display:block;width:100px;column-count:2;column-gap:20px";
    edits(
        &[
            columns,
            "display:block",
            "display:block;width:160px",
            columns,
        ],
        |doc, body, css| {
            let container = doc.append_element(Some(body), "div", Some(css));
            for style in [
                "display:block",
                "display:block;column-span:all",
                "display:block",
            ] {
                let child = doc.append_element(Some(container), "div", Some(style));
                doc.append_text(child, "ab cd ef gh");
            }
            container
        },
        |doc, id, step| {
            let node = &doc.nodes[id];
            let text = &doc.nodes[doc.nodes[node.children[0]].children[0]];
            assert_eq!(text.multicol_flow, matches!(step, 0 | 3));
            assert_eq!(
                doc.nodes.column_results(id).multicol_groups.len(),
                if text.multicol_flow { 2 } else { 0 }
            );
            if step == 0 {
                // A style-only bridge between layouts can remove the last
                // column style without consuming its old layout results.
                let mut cloned = doc.clone();
                cloned.set_element_inline_style(id, Some("display:block".into()));
                let cascade = cascaded(&cloned);
                drop(crate::layout::context::LayoutSession::bridged(
                    &mut cloned,
                    &cascade,
                ));
                assert!(!cloned.nodes[id].is_multicol_container());
                assert_eq!(cloned.nodes.column_results(id).multicol_groups.len(), 2);
                layout(&mut cloned);
                assert!(cloned.nodes.column_results(id).multicol_groups.is_empty());
            }
        },
    );
}

#[test]
fn removing_order_drops_the_projection_but_keeps_a_flattened_summary_first() {
    let ordered = "display:block;order:-2;height:10px";
    edits(
        &[ordered, "display:block;height:10px", ordered],
        |doc, body, css| {
            let flex = doc.append_element(Some(body), "div", Some("display:flex"));
            let details = doc.append_element(Some(flex), "details", Some("display:contents"));
            doc.set_element_attributes(details, vec![("open".into(), "".into())]);
            doc.append_element(Some(details), "div", Some("display:block;height:20px"));
            doc.append_element(Some(details), "summary", Some("display:block;height:30px"));
            doc.append_element(Some(flex), "div", Some(css))
        },
        |doc, id, step| {
            let parent = &doc.nodes[doc.parent_of(id).unwrap()];
            let summary = doc.nodes[parent.children[0]].children[1];
            assert_eq!(
                parent.child_projection().order_modified_children[0],
                if step == 1 { summary } else { id }
            );
        },
    );
}

#[test]
fn removing_table_parts_discards_the_previous_anonymous_boxes() {
    let row = "display:table-row";
    edits(
        &[row, "display:block", row],
        |doc, body, css| {
            let part = doc.append_element(Some(body), "div", Some(css));
            doc.append_text(part, "content");
            part
        },
        |doc, _, step| assert_eq!(doc.table_objects.tables.len(), usize::from(step != 1)),
    );
}

#[test]
fn removing_grid_order_discards_the_previous_projection() {
    let ordered = "display:block;order:1";
    edits(
        &[ordered, "display:block", ordered],
        |doc, body, css| {
            let grid = doc.append_element(
                Some(body),
                "div",
                Some("display:grid;grid-template-columns:50px 50px"),
            );
            let first = doc.append_element(Some(grid), "div", Some(css));
            doc.append_element(Some(grid), "div", Some("display:block;height:15px"));
            first
        },
        |doc, id, step| {
            let grid = &doc.nodes[doc.parent_of(id).unwrap()];
            assert_eq!(
                grid.child_projection().order_modified_children.is_empty(),
                step == 1
            );
            assert_eq!(grid.child_projection().grid_item_rows.len(), 2);
        },
    );
}

#[test]
fn generated_boxes_and_paragraph_owners_are_built_without_tables() {
    let (mut doc, body) = html_body();
    with_ahem(&mut doc);
    let flex = doc.append_element(Some(body), "div", Some("display:flex"));
    let grid = doc.append_element(Some(body), "div", Some("display:grid"));
    let generated = doc.append_element(Some(body), "p", Some("display:block;position:relative"));
    let letter = doc.append_element(Some(body), "section", Some("display:block"));
    doc.append_text(letter, "First letter");
    let mut rules = build_rule_tree(&doc);
    rules.add_stylesheet(
        "div::before {content:'item'} p::before {float:left;content:'float'}
         p::after {position:absolute;content:'abs'} section::first-letter {float:left}",
        Origin::Author,
    );
    let cascade = cascade(&doc, &rules).unwrap();
    crate::layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
    assert!(doc.table_objects.tables.is_empty());
    assert_eq!(doc.table_objects.paragraph_owner.len(), doc.nodes.len());
    for parent in [flex, grid] {
        assert!(doc.generated_items(parent)[0].is_some());
    }
    for pseudo in [PseudoElem::Before, PseudoElem::After] {
        assert!(doc.generated_float(generated, pseudo).is_some());
    }
    assert!(doc.first_letter_float(letter).is_some());
}
