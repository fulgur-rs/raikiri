use crate::Document;
use crate::layout::box_style_data::LayoutBase;
use crate::layout::test_support::{cascaded, page_box_800x600, with_ahem};
use crate::node::arena::BoxKey;
use raikiri_style::property::{BorderColor, BorderStyle, CssColor};
use std::fmt::Write;

fn fixture() -> (Document, usize) {
    let mut doc = Document::new();
    with_ahem(&mut doc);
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;margin:0;font:10px/1 Ahem"),
    );
    (doc, body)
}

fn exercise(
    styles: [&str; 2],
    build: impl Fn(&str) -> (Document, usize, [usize; 2]),
    check: impl Fn(&Document, &raikiri_style::CascadeResult, [usize; 2], bool) -> String,
) {
    let snapshot = |doc: &mut Document, nodes: [usize; 2], changed| {
        let cascade = cascaded(doc);
        crate::layout_single_page(doc, &cascade, page_box_800x600()).unwrap();
        let mut text = check(doc, &cascade, nodes, changed);
        for id in nodes {
            let n = &doc.nodes[id];
            writeln!(
                text,
                "{:?} {:?} {:?} {:?}",
                n.layout,
                n.ifc_multicol_fragments(),
                n.collapsed_border(),
                n.collapsed_corners()
            )
            .unwrap();
            for line in n.ifc_lines().unwrap_or_default() {
                writeln!(
                    text,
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
        text
    };
    let (mut doc, edited, nodes) = build(styles[0]);
    let mut snapshots = Vec::new();
    for (step, style) in [styles[0], styles[1], styles[0]].into_iter().enumerate() {
        if step > 0 {
            doc.set_element_inline_style(edited, Some(style.into()));
        }
        let (mut fresh, _, other) = build(style);
        let actual = snapshot(&mut doc, nodes, step == 1);
        assert_eq!(
            actual,
            snapshot(&mut fresh, other, step == 1),
            "step {step}"
        );
        snapshots.push(actual);
    }
    assert_ne!(snapshots[0], snapshots[1]);
    assert_eq!(snapshots[0], snapshots[2]);
}

#[test]
fn width_of_an_ordinary_multicol_child_changes_breaks_and_positions() {
    exercise(
        ["display:block;width:80px", "display:block;width:auto"],
        |child_style| {
            let (mut doc, body) = fixture();
            let columns = doc.append_element(
                Some(body),
                "div",
                Some("display:block;column-count:2;column-gap:20px;width:340px"),
            );
            let child = doc.append_element(Some(columns), "div", Some(child_style));
            doc.append_text(
                child,
                "xxx xxx xxx xxx xxx xxx xxx xxx xxx xxx xxx xxx xxx xxx xxx xxx",
            );
            (doc, child, [columns, child])
        },
        |doc, _, [_, child], auto| {
            let node = &doc.nodes[child];
            assert!(!node.is_multicol_container());
            assert_eq!(node.layout.size.width, if auto { 160.0 } else { 80.0 });
            let parts = node.ifc_multicol_fragments().unwrap();
            assert!(parts.iter().any(|p| p.fragmentainer == 1 && p.x > 0.0));
            assert_eq!(node.ifc_lines().unwrap().len(), if auto { 4 } else { 8 });
            String::new()
        },
    );
}

#[test]
fn a_separate_cell_contributes_its_own_color_to_the_collapsing_table() {
    exercise(
        [
            "display:table;border-collapse:collapse",
            "display:table;border-collapse:separate",
        ],
        |table_style| {
            let (mut doc, body) = fixture();
            let table = doc.append_element(Some(body), "table", Some(table_style));
            let row = doc.append_element(Some(table), "tr", Some("display:table-row"));
            let left = doc.append_element(Some(row), "td", Some("display:table-cell;border-collapse:separate;border:4px solid currentColor;color:#a04020"));
            let right = doc.append_element(
                Some(row),
                "td",
                Some("display:table-cell;border:1px solid currentColor;color:#0070a0"),
            );
            doc.append_text(left, "A");
            doc.append_text(right, "B");
            (doc, table, [left, right])
        },
        |doc, _, [left, right], separate| {
            if separate {
                assert!(doc.nodes[left].collapsed_border().is_none());
                assert!(doc.nodes[right].collapsed_border().is_none());
            } else {
                let winner = doc.nodes[right].collapsed_border().unwrap().left;
                assert_eq!(winner.width().px(), 4.0);
                assert_eq!(winner.style(), BorderStyle::Solid);
                assert_eq!(
                    winner.color,
                    BorderColor::Resolved(CssColor {
                        r: 160,
                        g: 64,
                        b: 32,
                        a: 255
                    })
                );
            }
            String::new()
        },
    );
}

#[test]
fn anonymous_table_and_cell_follow_distinct_sources_across_edits() {
    exercise(
        [
            "display:block;border-collapse:collapse;border-spacing:7px 13px;caption-side:bottom",
            "display:block;border-collapse:separate;border-spacing:5px 11px;caption-side:top",
        ],
        |style| {
            let (mut doc, body) = fixture();
            let parent = doc.append_element(Some(body), "div", Some(style));
            let row = doc.append_element(Some(parent), "div", Some("display:table-row;border-collapse:separate;border-spacing:17px 19px;caption-side:top"));
            doc.append_text(row, "A");
            (doc, parent, [parent, row])
        },
        |doc, cascade, [parent, row], _| {
            let mut snapshot = String::new();
            for (index, key, source) in [
                (
                    doc.nodes.anonymous_table_key(0),
                    BoxKey::AnonymousTable(0),
                    parent,
                ),
                (
                    doc.nodes.anonymous_cell_key(0),
                    BoxKey::AnonymousCell(0),
                    row,
                ),
            ] {
                let record = doc.box_style_data.get(key).unwrap();
                let LayoutBase::Synthetic(values) = &record.base else {
                    panic!("expected generated style")
                };
                let expected = &cascade.computed[source];
                assert_eq!(doc.ifc_source_owner(index), source);
                assert_eq!(values.border_collapse, expected.border_collapse);
                assert_eq!(values.border_spacing, expected.border_spacing);
                assert_eq!(values.caption_side, expected.caption_side);
                let n = doc.ifc_layout_node(index).unwrap();
                if source == parent {
                    assert_eq!(n.border_collapse, expected.border_collapse);
                    assert_eq!(n.border_spacing, expected.border_spacing);
                    assert_eq!(n.caption_side, expected.caption_side);
                }
                writeln!(
                    snapshot,
                    "{:?} {:?} {:?} {:?}",
                    n.layout, values.border_collapse, values.border_spacing, values.caption_side
                )
                .unwrap();
            }
            snapshot
        },
    );
}

#[test]
fn inline_descendants_stay_stateless_across_relayout_and_edits() {
    fn build(justify: bool, orphans: bool, table: bool) -> (Document, usize) {
        let (mut doc, body) = fixture();
        let parent = if table {
            let table = doc.append_element(
                Some(body),
                "table",
                Some("display:table;border-collapse:collapse;width:100%"),
            );
            let group = doc.append_element(Some(table), "tbody", Some("display:table-row-group"));
            let row = doc.append_element(Some(group), "tr", Some("display:table-row"));
            doc.append_element(
                Some(row),
                "td",
                Some("display:table-cell;border:1px solid;padding:2px"),
            )
        } else {
            body
        };
        if justify {
            doc.set_element_inline_style(
                body,
                Some("display:block;margin:0;font:10px/12px Ahem;text-align:justify".into()),
            );
        }
        let container = doc.append_element(Some(parent), "div", Some("display:block"));
        let mut middle = 0;
        for i in 0..1000 {
            let style = if orphans {
                "display:block;margin:0 0 4px;orphans:3;widows:3"
            } else {
                "display:block;margin:0 0 4px"
            };
            let p = doc.append_element(Some(container), "p", Some(style));
            if i == 500 {
                middle = p;
            }
            doc.append_text(p, format!("Item {i} "));
            for _ in 0..8 {
                for (tag, text) in [("span", "alpha "), ("em", "beta ")] {
                    let inline = doc.append_element(Some(p), tag, Some("display:inline"));
                    doc.append_text(inline, text);
                }
            }
            doc.append_text(p, "end.");
        }
        (doc, middle)
    }

    fn layout(doc: &mut Document, expected: usize) -> String {
        let cascade = cascaded(doc);
        let mut page = page_box_800x600();
        page.width = 640.0;
        page.height = 480.0;
        crate::layout_single_page(doc, &cascade, page).unwrap();
        let mut inlines = 0;
        let mut snapshot = String::new();
        for node in doc.nodes.layout_nodes() {
            if matches!(node.tag_name(), Some("span" | "em")) {
                inlines += 1;
                assert!(!node.has_box_state());
            }
            writeln!(snapshot, "{:?}", node.layout).unwrap();
            for line in node.ifc_lines().unwrap_or_default() {
                writeln!(
                    snapshot,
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
        assert_eq!(inlines, 16_000);
        assert_eq!(
            doc.nodes.iter().filter(|node| node.has_box_state()).count(),
            expected
        );
        snapshot
    }

    for (justify, orphans, table) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let expected = if table { 1007 } else { 1003 };
        let (mut doc, middle) = build(justify, orphans, table);
        let initial = layout(&mut doc, expected);
        assert!(initial == layout(&mut doc, expected));
        let style = "display:block;margin:0 0 4px;width:170px;orphans:4;widows:4";
        doc.set_element_inline_style(middle, Some(style.into()));
        let edited = layout(&mut doc, expected);
        assert!(initial != edited);
        let (mut fresh, other) = build(justify, orphans, table);
        fresh.set_element_inline_style(other, Some(style.into()));
        assert!(edited == layout(&mut fresh, expected));
    }
}

#[test]
fn becoming_an_inline_discards_old_paragraph_and_table_inputs() {
    exercise(
        [
            "display:table-cell;width:120px;text-align:end;text-align-last:right;text-indent:10px hanging;orphans:4;widows:5;caption-side:bottom;border-collapse:collapse;border-spacing:3px",
            "display:inline;width:60px;text-align:justify;text-indent:3px;orphans:3;widows:3",
        ],
        |style| {
            let (mut doc, body) = fixture();
            let child = doc.append_element(Some(body), "span", Some(style));
            doc.append_text(child, "xxx xxx xxx");
            (doc, child, [body, child])
        },
        |doc, cascade, [_, child], inline| {
            let node = &doc.nodes[child];
            let initial = raikiri_style::ComputedValues::initial();
            let expected = if inline {
                &initial
            } else {
                &cascade.computed[child]
            };
            assert_eq!(node.static_position_text_align, expected.text_align);
            assert_eq!(
                node.static_position_text_align_last,
                expected.text_align_last
            );
            assert_eq!(node.static_position_text_indent, expected.text_indent);
            assert_eq!(
                node.static_position_text_indent_hanging,
                expected.text_indent_hanging
            );
            assert_eq!(node.paragraph_orphans, expected.orphans as usize);
            assert_eq!(node.paragraph_widows, expected.widows as usize);
            assert_eq!(node.multicol_auto_width, inline);
            assert_eq!(node.computed_border.is_none(), inline);
            assert_eq!(node.caption_side, expected.caption_side);
            assert_eq!(node.border_collapse, expected.border_collapse);
            assert_eq!(node.border_spacing, expected.border_spacing);
            String::new()
        },
    );
}

#[test]
fn an_inline_document_element_still_owns_its_paragraph() {
    exercise(
        [
            "display:inline;position:relative;width:240px;text-align:right",
            "display:inline;position:relative;width:240px",
        ],
        |style| {
            let mut doc = Document::new();
            let root = doc.append_element(Some(0), "html", Some(style));
            let child = doc.append_element(
                Some(root),
                "span",
                Some("display:inline;position:absolute;width:20px;height:10px"),
            );
            doc.append_element(Some(root), "body", Some("display:block;margin:0"));
            (doc, root, [root, child])
        },
        |doc, cascade, [root, child], start| {
            let x = crate::layout::test_support::absolute_rect(doc, child).0;
            assert_eq!(x, if start { 0.0 } else { 240.0 });
            assert_eq!(
                doc.nodes[root].static_position_text_align,
                cascade.computed[root].text_align
            );
            String::new()
        },
    );
}
