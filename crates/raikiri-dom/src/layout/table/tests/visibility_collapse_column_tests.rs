use super::*;

/// A column box under the table: a `<col>`, a `<colgroup>` holding `<col>`
/// children, or a `<colgroup>` of its own `span` columns.
enum Column {
    Col(&'static str, Option<u32>),
    Group(&'static str, Vec<&'static str>),
    EmptyGroup(&'static str, Option<u32>),
    /// A `<colgroup span>` that also holds `<col>` children.
    SpannedGroup(&'static str, u32, Vec<&'static str>),
    /// A comment, which is no node of the document the table sees.
    Comment,
    /// A `display: contents` element that is never rendered, whatever its
    /// style says (`<template>`), holding column boxes.
    NeverRendered(Vec<Column>),
    /// A `display: contents` element whose children are column boxes.
    Contents(Vec<Column>),
    /// A `<colgroup>` (with an optional `span`) holding a
    /// `display: contents` element that holds `<col>` children.
    GroupWithContents(&'static str, Option<u32>, Vec<&'static str>),
}

struct ColumnFixture {
    doc: Document,
    table: usize,
    /// Cells by row, then by column.
    cells: Vec<Vec<usize>>,
    /// The cell of the extra last row that spans every column.
    spanning: Option<usize>,
}

const SEPARATE: &str = "display:table;border-spacing:10px";
const COLLAPSING: &str = "display:table;border-collapse:collapse";
const FIXED: &str = "display:table;table-layout:fixed;width:200px;border-spacing:10px";
const MIN_WIDTH: &str = "display:table;min-width:300px;border-spacing:10px";
const COL: &str = "display:table-column";
const COLLAPSED_COL: &str = "display:table-column;visibility:collapse";
const COLLAPSED_GROUP: &str = "display:table-column-group;visibility:collapse";
const GROUP: &str = "display:table-column-group";

fn set_attribute(doc: &mut Document, node: usize, name: &str, value: impl ToString) {
    doc.set_element_attributes(node, vec![(name.into(), value.to_string().into())]);
}

/// Append `column` under `parent`.
fn append_column(doc: &mut Document, parent: usize, column: &Column) {
    match column {
        Column::Col(css, span) => {
            let col = doc.append_element(Some(parent), "div", Some(*css));
            if let Some(span) = span {
                set_attribute(doc, col, "span", span);
            }
        }
        Column::Group(css, children) => {
            let group = doc.append_element(Some(parent), "div", Some(*css));
            for child in children {
                doc.append_element(Some(group), "div", Some(*child));
            }
        }
        Column::SpannedGroup(css, span, children) => {
            let group = doc.append_element(Some(parent), "div", Some(*css));
            set_attribute(doc, group, "span", span);
            for child in children {
                doc.append_element(Some(group), "div", Some(*child));
            }
        }
        Column::EmptyGroup(css, span) => {
            let group = doc.append_element(Some(parent), "div", Some(*css));
            if let Some(span) = span {
                set_attribute(doc, group, "span", span);
            }
        }
        Column::Comment => {
            doc.append_comment(Some(parent), "between columns");
        }
        Column::NeverRendered(children) => {
            let wrapper = doc.append_element(Some(parent), "template", Some("display:contents"));
            for child in children {
                append_column(doc, wrapper, child);
            }
        }
        Column::Contents(children) => {
            let wrapper = doc.append_element(Some(parent), "div", Some("display:contents"));
            for child in children {
                append_column(doc, wrapper, child);
            }
        }
        Column::GroupWithContents(css, span, children) => {
            let group = doc.append_element(Some(parent), "div", Some(*css));
            if let Some(span) = span {
                set_attribute(doc, group, "span", span);
            }
            let wrapper = doc.append_element(Some(group), "div", Some("display:contents"));
            for child in children {
                doc.append_element(Some(wrapper), "div", Some(*child));
            }
        }
    }
}

/// A table with `columns` as its column boxes and `rows` rows of one 20px
/// tall cell per entry of `widths`. With `spanning` set, a last row holds a
/// single cell of that authored width spanning every column. `cell_css` is
/// appended to each cell's style.
fn table_with(
    table_css: &str,
    columns: &[Column],
    widths: &[f32],
    rows: usize,
    spanning: Option<f32>,
    cell_css: &str,
) -> ColumnFixture {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let table = doc.append_element(Some(body), "div", Some(table_css));
    for column in columns {
        append_column(&mut doc, table, column);
    }
    let mut cells = Vec::new();
    for _ in 0..rows {
        let row = doc.append_element(Some(table), "div", Some("display:table-row"));
        cells.push(
            widths
                .iter()
                .map(|width| {
                    doc.append_element(
                        Some(row),
                        "div",
                        Some(format!(
                            "display:table-cell;width:{width}px;height:20px;padding:0;box-sizing:border-box;{cell_css}"
                        )),
                    )
                })
                .collect(),
        );
    }
    let spanning = spanning.map(|width| {
        let row = doc.append_element(Some(table), "div", Some("display:table-row"));
        let cell = doc.append_element(
            Some(row),
            "div",
            Some(format!(
                "display:table-cell;width:{width}px;height:20px;padding:0;box-sizing:border-box;{cell_css}"
            )),
        );
        set_attribute(&mut doc, cell, "colspan", widths.len());
        cell
    });
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    crate::layout::layout_single_page(&mut doc, &computed, PageBox::A4).unwrap();
    ColumnFixture {
        doc,
        table,
        cells,
        spanning,
    }
}

fn three_columns(table_css: &str, middle: &'static str) -> ColumnFixture {
    table_with(
        table_css,
        &[
            Column::Col(COL, None),
            Column::Col(middle, None),
            Column::Col(COL, None),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "",
    )
}

/// The cell's left edge and width.
fn column_box(doc: &Document, cell: usize) -> (f32, f32) {
    let layout = doc.nodes[cell].layout;
    (layout.location.x, layout.size.width)
}

fn table_size(fixture: &ColumnFixture) -> (f32, f32) {
    let layout = fixture.doc.nodes[fixture.table].layout;
    (layout.size.width, layout.size.height)
}

#[test]
fn a_collapsed_column_loses_its_width_and_spacing() {
    let fixture = three_columns(SEPARATE, COLLAPSED_COL);
    // 10px spacing around the two columns that remain, none for the third.
    assert_eq!(table_size(&fixture), (110.0, 40.0));
    let cells = &fixture.cells[0];
    assert_eq!(column_box(&fixture.doc, cells[0]), (10.0, 30.0));
    assert_eq!(column_box(&fixture.doc, cells[1]).1, 0.0);
    assert_eq!(column_box(&fixture.doc, cells[2]), (50.0, 50.0));
}

#[test]
fn collapsing_the_first_column_leaves_one_leading_gap() {
    let fixture = table_with(
        SEPARATE,
        &[
            Column::Col(COLLAPSED_COL, None),
            Column::Col(COL, None),
            Column::Col(COL, None),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&fixture).0, 120.0);
    let cells = &fixture.cells[0];
    assert_eq!(column_box(&fixture.doc, cells[1]), (10.0, 40.0));
    assert_eq!(column_box(&fixture.doc, cells[2]), (60.0, 50.0));
}

#[test]
fn collapsing_the_last_column_leaves_one_trailing_gap() {
    let fixture = table_with(
        SEPARATE,
        &[
            Column::Col(COL, None),
            Column::Col(COL, None),
            Column::Col(COLLAPSED_COL, None),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&fixture).0, 100.0);
}

#[test]
fn a_column_group_collapses_its_columns() {
    let fixture = table_with(
        SEPARATE,
        &[
            Column::Group(COLLAPSED_GROUP, vec![COL, COL]),
            Column::Col(COL, None),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&fixture).0, 70.0);
    assert_eq!(column_box(&fixture.doc, fixture.cells[0][2]), (10.0, 50.0));
}

#[test]
fn a_column_group_ignores_children_that_are_not_columns() {
    let fixture = table_with(
        SEPARATE,
        &[Column::Group(GROUP, vec![COL, "display:block"])],
        &[30.0, 40.0],
        1,
        None,
        "",
    );
    // The stray child is no column, so only the first column has a box.
    assert_eq!(table_size(&fixture).0, 10.0 + 30.0 + 10.0 + 40.0 + 10.0);
}

#[test]
fn a_column_group_without_columns_stands_for_its_span() {
    let fixture = table_with(
        SEPARATE,
        &[
            Column::EmptyGroup(COLLAPSED_GROUP, Some(2)),
            Column::Group(GROUP, vec![COL]),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&fixture).0, 70.0);
    // One empty group is one column.
    let single = table_with(
        SEPARATE,
        &[Column::EmptyGroup(COLLAPSED_GROUP, None)],
        &[30.0, 40.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&single).0, 60.0);
}

#[test]
fn a_table_whose_columns_all_collapse_keeps_no_spacing_and_its_height() {
    let fixture = table_with(
        SEPARATE,
        &[Column::Group(COLLAPSED_GROUP, vec![COL, COL])],
        &[30.0, 40.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&fixture), (0.0, 40.0));
}

#[test]
fn a_cell_spanning_a_collapsed_column_shrinks_and_clips_without_widening_the_rest() {
    let fixture = table_with(
        SEPARATE,
        &[
            Column::Col(COL, None),
            Column::Col(COLLAPSED_COL, None),
            Column::Col(COL, None),
        ],
        &[30.0, 40.0, 50.0],
        1,
        Some(300.0),
        "",
    );
    let doc = &fixture.doc;
    let span = fixture.spanning.unwrap();
    // The remaining columns and the gap between them.
    assert_eq!(column_box(doc, span), (10.0, 30.0 + 10.0 + 50.0));
    assert!(doc.nodes[span].clips_collapsed_table_span);
    assert_eq!(table_size(&fixture).0, 110.0);
    // Cells that span nothing collapsed do not clip.
    assert!(!doc.nodes[fixture.cells[0][0]].clips_collapsed_table_span);
}

#[test]
fn cells_in_a_collapsed_column_have_no_extent_and_clip() {
    let fixture = table_with(
        SEPARATE,
        &[
            Column::Col(COL, None),
            Column::Col(COLLAPSED_COL, None),
            Column::Col(COL, None),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "padding:0 5px;border:3px solid black",
    );
    let doc = &fixture.doc;
    let cell = doc.nodes[fixture.cells[0][1]].layout;
    assert_eq!(cell.size.width, 0.0);
    assert_eq!(cell.padding.left + cell.padding.right, 0.0);
    assert_eq!(cell.border.left + cell.border.right, 0.0);
    assert!(doc.nodes[fixture.cells[0][1]].clips_collapsed_table_span);
}

#[test]
fn a_collapsed_column_leaves_the_row_height_it_gave() {
    // The cell of the collapsed column would wrap onto many lines at no
    // width; the row keeps the single line it measured before the collapse.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let table = doc.append_element(Some(body), "div", Some(SEPARATE));
    doc.append_element(Some(table), "div", Some(COLLAPSED_COL));
    doc.append_element(Some(table), "div", Some(COL));
    let row = doc.append_element(Some(table), "div", Some("display:table-row"));
    for text in ["XXXX XXXX XXXX", "X"] {
        let cell = doc.append_element(
            Some(row),
            "div",
            Some("display:table-cell;padding:0;font-family:Ahem;font-size:20px;line-height:20px"),
        );
        doc.append_text(cell, text);
    }
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    crate::layout::layout_single_page(&mut doc, &computed, PageBox::A4).unwrap();
    let layout = doc.nodes[table].layout;
    assert_eq!(layout.size.height, 40.0);
}

/// A table row for [`rows_height`]: its style, then its (style, text) cells. A
/// cell style that starts with `colspan=N;` makes the cell span `N` columns.
type Row<'a> = (&'a str, &'a [(&'a str, &'a str)]);

const COLLAPSED_ROW: &str = "visibility:collapse";

/// The height of a collapsed-border table with the given column boxes and
/// `rows`, whose cells are set in 10px Ahem. Fixed layout at `width` hands
/// every column an equal share of what the borders leave, so a cell wraps by
/// how much border the table spends.
fn rows_height(width: u32, columns: &[&'static str], rows: &[Row]) -> f32 {
    let (doc, table, _) = laid_out_rows("table-layout:fixed", width, columns, rows);
    doc.nodes[table].layout.size.height
}

/// The fixed table's height with the requested Ahem face actually loaded.
fn rows_height_with_ahem(width: u32, columns: &[&'static str], rows: &[Row]) -> f32 {
    let (doc, table, _) = laid_out_rows_with_font("table-layout:fixed", width, columns, rows, true);
    doc.nodes[table].layout.size.height
}

/// The table [`rows_height`] measures, laid out with `table_css` besides its
/// `width`, and its cells by row.
fn laid_out_rows(
    table_css: &str,
    width: u32,
    columns: &[&'static str],
    rows: &[Row],
) -> (Document, usize, Vec<Vec<usize>>) {
    laid_out_rows_with_font(table_css, width, columns, rows, false)
}

fn laid_out_rows_with_font(
    table_css: &str,
    width: u32,
    columns: &[&'static str],
    rows: &[Row],
    load_ahem: bool,
) -> (Document, usize, Vec<Vec<usize>>) {
    let mut doc = Document::new();
    if load_ahem {
        crate::layout::test_support::with_ahem(&mut doc);
    }
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let table = doc.append_element(
        Some(body),
        "div",
        Some(format!(
            "display:table;{table_css};border-collapse:collapse;width:{width}px"
        )),
    );
    for css in columns {
        doc.append_element(Some(table), "div", Some(*css));
    }
    let mut by_row = Vec::new();
    for &(row_css, cells) in rows {
        let row = doc.append_element(
            Some(table),
            "div",
            Some(format!("display:table-row;{row_css}")),
        );
        let mut ids = Vec::new();
        for &(css, text) in cells {
            let (colspan, css) = css
                .strip_prefix("colspan=")
                .and_then(|rest| rest.split_once(';'))
                .map_or((None, css), |(span, rest)| (Some(span), rest));
            let cell = doc.append_element(
                Some(row),
                "div",
                Some(format!(
                    "display:table-cell;padding:0;font-family:Ahem;font-size:10px;line-height:10px;{css}"
                )),
            );
            if let Some(span) = colspan {
                set_attribute(&mut doc, cell, "colspan", span);
            }
            // A text after `#` is set in a block box inside the cell.
            if let Some(text) = text.strip_prefix('#') {
                let block = doc.append_element(Some(cell), "div", Some("display:block"));
                doc.append_text(block, text);
            } else {
                doc.append_text(cell, text);
            }
            ids.push(cell);
        }
        by_row.push(ids);
    }
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    crate::layout::layout_single_page(&mut doc, &computed, PageBox::A4).unwrap();
    (doc, table, by_row)
}

#[test]
fn a_collapsed_edge_column_keeps_its_border_in_the_widths_rows_are_measured_at() {
    // The collapsed first column's 20px left border is the table's left edge
    // until it collapses, and it narrows the columns the row heights are
    // measured at. The text wraps there as in the table that never collapsed.
    let wraps = "X X X X X X";
    let first: [Row; 2] = [
        ("", &[("border-left:20px solid black", "X"), ("", "X")]),
        ("", &[("", wraps), ("", "X")]),
    ];
    let measured = rows_height_with_ahem(110, &[COLLAPSED_COL, COL], &first);
    assert_eq!(measured, rows_height_with_ahem(110, &[COL, COL], &first));
    assert_eq!(measured, 30.0);
    // The same holds at the other edge.
    let last: [Row; 2] = [
        ("", &[("", "X"), ("border-right:20px solid black", "X")]),
        ("", &[("", "X"), ("", wraps)]),
    ];
    let measured = rows_height_with_ahem(110, &[COL, COLLAPSED_COL], &last);
    assert_eq!(measured, rows_height_with_ahem(110, &[COL, COL], &last));
    assert_eq!(measured, 30.0);
}

#[test]
fn a_collapsed_column_keeps_its_overlaps_in_the_widths_rows_are_measured_at() {
    // Borders that meet inside the table overlap by their shared width. With
    // the middle column collapsed, the cells beside it meet each other; the
    // widths the rows are measured at still count the lines on both sides of
    // the collapsed column.
    let bordered = "border:10px solid black";
    let cells: [Row; 1] = [(
        "",
        &[(bordered, "X"), (bordered, "X"), (bordered, "X X X X X X")],
    )];
    let measured = rows_height_with_ahem(118, &[COL, COLLAPSED_COL, COL], &cells);
    assert_eq!(
        measured,
        rows_height_with_ahem(118, &[COL, COL, COL], &cells)
    );
    // Chromium 152 with the same loaded 10px Ahem face gives 80px.
    assert_eq!(measured, 80.0);
}

#[test]
fn a_collapsed_column_is_measured_with_the_borders_it_shares_with_a_neighbour() {
    // The neighbour's wide border is also the collapsed cell's right border
    // while the column is in place, which narrows the text there.
    let rows: [Row; 1] = [(
        "",
        &[("", "X X X X X X"), ("border-left:20px solid black", "X")],
    )];
    let measured = rows_height(100, &[COLLAPSED_COL, COL], &rows);
    assert_eq!(measured, rows_height(100, &[COL, COL], &rows));
    assert_eq!(measured, 20.0);
}

/// A wrapping cell and a collapsed cell with a wide border on the side that
/// faces it.
const WRAPS: &str = "X X X X X X";

#[test]
fn a_column_after_a_collapsed_one_is_measured_with_the_borders_it_had_beside_it() {
    // The collapsed cell's wide right border is also the neighbour's left
    // border while the column is in place: its inner half narrows the 35px
    // column to 25px, one letter a line. The row keeps the height it had.
    let rows: [Row; 1] = [(
        "",
        &[
            ("", "X"),
            ("border-right:20px solid black", "X"),
            ("", WRAPS),
        ],
    )];
    let measured = rows_height_with_ahem(105, &[COL, COLLAPSED_COL, COL], &rows);
    assert_eq!(
        measured,
        rows_height_with_ahem(105, &[COL, COL, COL], &rows)
    );
    // Chromium 158 with the same loaded 10px Ahem face gives 60px.
    assert_eq!(measured, 60.0);
}

#[test]
fn a_column_before_a_collapsed_one_is_measured_with_the_borders_it_had_beside_it() {
    let rows: [Row; 1] = [(
        "",
        &[
            ("", WRAPS),
            ("border-left:20px solid black", "X"),
            ("", "X"),
        ],
    )];
    let measured = rows_height_with_ahem(105, &[COL, COLLAPSED_COL, COL], &rows);
    assert_eq!(
        measured,
        rows_height_with_ahem(105, &[COL, COL, COL], &rows)
    );
    // Chromium 158 gives 60px here too.
    assert_eq!(measured, 60.0);
}

#[test]
fn an_automatic_table_sizes_the_columns_in_place_with_the_borders_they_had() {
    // The wide border adds to the next cell's max-content width while the
    // column is in place, so it changes how the columns the rows are measured
    // at share the table.
    let rows: [Row; 1] = [(
        "",
        &[
            ("", "X"),
            ("border-right:20px solid black", "X"),
            ("", WRAPS),
        ],
    )];
    let height = |columns: &[&'static str]| {
        let (doc, table, _) = laid_out_rows("table-layout:auto", 100, columns, &rows);
        doc.nodes[table].layout.size.height
    };
    let measured = height(&[COL, COLLAPSED_COL, COL]);
    assert_eq!(measured, height(&[COL, COL, COL]));
    assert_eq!(measured, 10.0);
}

#[test]
fn a_block_cell_beside_a_collapsed_column_keeps_the_inner_half_of_its_border() {
    // The borders resolve over the whole grid, the collapsed column included:
    // the cell after it keeps the inner half of the collapsed cell's wide
    // right border, and its block box starts 10px in, as in Chromium 158.
    let with: [Row; 1] = [(
        "",
        &[
            ("", "#X X"),
            ("border-right:20px solid black", "#X"),
            ("", "#X X X X X X"),
        ],
    )];
    let (doc, table, cells) =
        laid_out_rows("table-layout:auto", 100, &[COL, COLLAPSED_COL, COL], &with);
    let (first, last) = (cells[0][0], cells[0][2]);
    let block = doc.nodes[last].children[0];
    assert_eq!(doc.nodes[last].layout.border.left, 10.0);
    assert_eq!(doc.nodes[block].layout.location.x, 10.0);
    // The cells that show fill the table between them.
    assert_eq!(
        doc.nodes[first].layout.size.width + doc.nodes[last].layout.size.width,
        doc.nodes[table].layout.size.width,
    );
}

#[test]
fn a_cell_beside_a_collapsed_column_breaks_its_lines_inside_the_half_border_it_keeps() {
    // The collapsed cell's 20px right border still meets the next cell, which
    // keeps its inner half and breaks its lines 10px narrower than its
    // column, as in Chromium 158.
    let rows: [Row; 1] = [(
        "",
        &[
            ("", "X"),
            ("border-right:20px solid black", "X"),
            ("", WRAPS),
        ],
    )];
    let columns = [
        "display:table-column;width:40px",
        "display:table-column;visibility:collapse;width:40px",
        "display:table-column;width:40px",
    ];
    for (width, column_width) in [(120, 40.0), (180, 60.0)] {
        let (doc, table, cells) = laid_out_rows("table-layout:fixed", width, &columns, &rows);
        let cell = cells[0][2];
        let lines = doc.nodes[cell]
            .ifc
            .as_ref()
            .and_then(|root| root.lines.as_ref())
            .expect("the cell breaks its text into lines");
        assert_eq!(doc.nodes[cell].layout.size.width, column_width);
        assert_eq!(lines.width, column_width - 10.0);
        assert_eq!(doc.nodes[table].layout.size.width, column_width * 2.0);
    }
}

#[test]
fn a_cell_beside_a_collapsed_column_fills_the_row_its_lines_set() {
    // The cell breaks its text into three lines of 10px inside the half
    // border it keeps, which set the row's 30px: bottom alignment leaves no
    // room above them (Chromium 158).
    let columns = [
        "display:table-column;width:40px",
        "display:table-column;visibility:collapse;width:40px",
        "display:table-column;width:40px",
    ];
    for text in [WRAPS, "#X X X X X X"] {
        let rows: [Row; 1] = [(
            "",
            &[
                ("", "X"),
                ("border-right:20px solid black", "X"),
                ("vertical-align:bottom", text),
            ],
        )];
        let (doc, _, cells) =
            laid_out_rows_with_font("table-layout:fixed", 120, &columns, &rows, true);
        let layout = doc.nodes[cells[0][2]].layout;
        assert_eq!(layout.size.height, 30.0, "{text}");
        assert_eq!(layout.padding.top, 0.0, "{text}");
    }
}

#[test]
fn a_border_only_a_collapsed_column_gives_the_rows_is_not_counted_twice() {
    // While the column is in place its cell's bottom border is the line
    // between the rows, and the cell below takes it as its top border. The
    // rows that remain overlap no such line, so measuring both cells with it
    // would leave the table a border taller than before the collapse.
    let rows: [Row; 2] = [
        (
            "",
            &[
                ("", "X"),
                ("border-bottom:20px solid black", "X"),
                ("", "X"),
            ],
        ),
        ("", &[("", "X"), ("", "X"), ("", "X")]),
    ];
    let measured = rows_height(120, &[COL, COLLAPSED_COL, COL], &rows);
    assert_eq!(measured, rows_height(120, &[COL, COL, COL], &rows));
    assert_eq!(measured, 40.0);
}

/// The height of the table `rows` make with its middle column collapsed. The
/// table must lay out as it does with the column in place: the same height,
/// and the last row starting at the same place.
fn height_of_a_table_that_lays_out_like_the_uncollapsed_one(rows: &[Row]) -> f32 {
    height_of_collapsed_columns_that_lay_out_like_the_uncollapsed_ones(
        &[COL, COLLAPSED_COL, COL],
        &[COL, COL, COL],
        rows,
    )
}

/// The height of the table `rows` make with `collapsed` columns, which must be
/// that of the table with `uncollapsed` columns, and its last row must start
/// at the same place.
fn height_of_collapsed_columns_that_lay_out_like_the_uncollapsed_ones(
    collapsed: &[&'static str],
    uncollapsed: &[&'static str],
    rows: &[Row],
) -> f32 {
    let laid_out = |columns: &[&'static str]| {
        let (doc, table, cells) = laid_out_rows("table-layout:fixed", 120, columns, rows);
        let last = *cells
            .last()
            .and_then(|row| row.last())
            .expect("a cell in the last row");
        (
            doc.nodes[table].layout.size.height,
            crate::layout::test_support::absolute_rect(&doc, last).1,
        )
    };
    let collapsed = laid_out(collapsed);
    assert_eq!(collapsed, laid_out(uncollapsed));
    collapsed.0
}

#[test]
fn borders_on_both_sides_of_a_row_line_that_only_a_collapsed_column_has_overlap() {
    // With the column in place its two cells share the line between the rows:
    // the bottom border of the one above and the top border of the one below
    // are one 20px line. The rows that remain have no such line, but the rows
    // keep the heights those cells gave them, so the line is still counted
    // once and not twice.
    let rows: [Row; 2] = [
        (
            "",
            &[
                ("", "X"),
                ("border-bottom:20px solid black", "X"),
                ("", "X"),
            ],
        ),
        (
            "",
            &[("", "X"), ("border-top:20px solid black", "X"), ("", "X")],
        ),
    ];
    assert_eq!(
        height_of_a_table_that_lays_out_like_the_uncollapsed_one(&rows),
        40.0
    );
}

#[test]
fn the_wider_border_of_a_row_line_only_a_collapsed_column_has_is_the_line() {
    // The line is as wide as the wider of the two borders that meet there.
    let rows: [Row; 2] = [
        (
            "",
            &[
                ("", "X"),
                ("border-bottom:20px solid black", "X"),
                ("", "X"),
            ],
        ),
        (
            "",
            &[("", "X"), ("border-top:10px solid black", "X"), ("", "X")],
        ),
    ];
    assert_eq!(
        height_of_a_table_that_lays_out_like_the_uncollapsed_one(&rows),
        40.0
    );
}

#[test]
fn a_row_line_a_collapsed_column_shares_is_wider_than_the_one_the_other_columns_share() {
    // The cells beside the collapsed column share a 5px line; the collapsed
    // column's cells share a 20px one, which sets the overlap of the rows.
    let rows: [Row; 2] = [
        (
            "",
            &[
                ("border-bottom:5px solid black", "X"),
                ("border-bottom:20px solid black", "X"),
                ("", "X"),
            ],
        ),
        (
            "",
            &[
                ("border-top:5px solid black", "X"),
                ("border-top:20px solid black", "X"),
                ("", "X"),
            ],
        ),
    ];
    assert_eq!(
        height_of_a_table_that_lays_out_like_the_uncollapsed_one(&rows),
        40.0
    );
}

#[test]
fn a_collapsed_row_between_the_rows_a_collapsed_column_gives_a_line_leaves_that_line() {
    // The rows around a collapsed row meet at the line their cells share.
    let rows: [Row; 3] = [
        (
            "",
            &[
                ("", "X"),
                ("border-bottom:20px solid black", "X"),
                ("", "X"),
            ],
        ),
        (COLLAPSED_ROW, &[("", "X"), ("", "X"), ("", "X")]),
        (
            "",
            &[("", "X"), ("border-top:20px solid black", "X"), ("", "X")],
        ),
    ];
    assert_eq!(
        height_of_a_table_that_lays_out_like_the_uncollapsed_one(&rows),
        40.0
    );
}

#[test]
fn a_table_whose_columns_all_collapse_keeps_the_row_lines_its_cells_share() {
    // No column remains to overlap the rows, yet they keep the heights their
    // cells gave them, so the line the cells share is still counted once.
    let rows: [Row; 2] = [
        ("", &[("border-bottom:20px solid black", "X")]),
        ("", &[("border-top:20px solid black", "X")]),
    ];
    assert_eq!(
        height_of_collapsed_columns_that_lay_out_like_the_uncollapsed_ones(
            &[COLLAPSED_COL],
            &[COL],
            &rows,
        ),
        40.0
    );
}

#[test]
fn a_cell_spanning_a_collapsed_column_overlaps_the_rows_by_the_border_it_keeps() {
    // The cell above spans the collapsed column and the one beside it. With
    // the column in place it takes the 20px top border of the cell below the
    // collapsed column as its own bottom border. The rows that remain give it
    // none, so it is measured without it, and the rows overlap by the borders
    // they are measured with: the second row does not start above the end of
    // the first.
    let rows: [Row; 2] = [
        ("", &[("colspan=2;", "X")]),
        ("", &[("border-top:20px solid black", "X"), ("", "X")]),
    ];
    assert_eq!(
        height_of_collapsed_columns_that_lay_out_like_the_uncollapsed_ones(
            &[COLLAPSED_COL, COL],
            &[COL, COL],
            &rows,
        ),
        40.0
    );
}

#[test]
fn a_collapsed_row_stays_out_of_the_borders_measured_with_the_columns_in_place() {
    // The collapsed row's wide border never takes part in resolution, so it
    // does not narrow the widths the other rows are measured at.
    let kept: [Row; 2] = [
        ("", &[("border-left:20px solid black", "X"), ("", "X")]),
        ("", &[("", "X X X X X X"), ("", "X")]),
    ];
    let with_collapsed: [Row; 3] = [
        kept[0],
        kept[1],
        (
            COLLAPSED_ROW,
            &[("border-left:60px solid black", "X"), ("", "X")],
        ),
    ];
    let measured = rows_height(90, &[COLLAPSED_COL, COL], &with_collapsed);
    assert_eq!(measured, rows_height(90, &[COLLAPSED_COL, COL], &kept));
    assert_eq!(measured, 30.0);
}

#[test]
fn a_table_whose_rows_and_columns_all_collapse_has_no_height() {
    let only: [Row; 1] = [(
        COLLAPSED_ROW,
        &[("border-left:20px solid black", "X"), ("", "X")],
    )];
    assert_eq!(rows_height(120, &[COLLAPSED_COL, COL], &only), 0.0);
}

#[test]
fn a_collapsed_column_lays_out_like_a_table_without_it() {
    // In auto layout, both border models are as wide as one that never had the
    // column, and the columns that remain sit where they would there.
    for table_css in [SEPARATE, COLLAPSING, MIN_WIDTH] {
        for cell_css in ["", "border:2px solid black"] {
            let collapsed = table_with(
                table_css,
                &[
                    Column::Col(COL, None),
                    Column::Col(COLLAPSED_COL, None),
                    Column::Col(COL, None),
                ],
                &[30.0, 40.0, 50.0],
                2,
                None,
                cell_css,
            );
            let without = table_with(
                table_css,
                &[Column::Col(COL, None), Column::Col(COL, None)],
                &[30.0, 50.0],
                2,
                None,
                cell_css,
            );
            assert_eq!(
                table_size(&collapsed),
                table_size(&without),
                "{table_css} {cell_css}"
            );
            for row in 0..2 {
                assert_eq!(
                    column_box(&collapsed.doc, collapsed.cells[row][0]),
                    column_box(&without.doc, without.cells[row][0]),
                    "{table_css} {cell_css}"
                );
                assert_eq!(
                    column_box(&collapsed.doc, collapsed.cells[row][2]),
                    column_box(&without.doc, without.cells[row][1]),
                    "{table_css} {cell_css}"
                );
            }
        }
    }
}

#[test]
fn collapsed_columns_resolve_borders_against_the_table_edge() {
    // The first column's wide border would otherwise decide the table's left
    // edge; once it collapses the column after it meets the table border.
    let fixture = table_with(
        COLLAPSING,
        &[Column::Col(COLLAPSED_COL, None), Column::Col(COL, None)],
        &[30.0, 50.0],
        1,
        None,
        "",
    );
    let wide = fixture.doc.nodes[fixture.cells[0][0]].layout;
    assert_eq!(wide.size.width, 0.0);
    let reference = three_columns(COLLAPSING, COL);
    assert!(table_size(&fixture).0 < table_size(&reference).0);
}

#[test]
fn a_column_group_without_columns_or_width_adds_no_columns() {
    // `<colgroup span=3>` stands for three columns, but the two that no cell
    // starts in state no width, so the table leaves them out together with
    // their spacing, as Chromium does.
    let with_group = table_with(
        SEPARATE,
        &[Column::EmptyGroup(GROUP, Some(3))],
        &[30.0],
        1,
        None,
        "",
    );
    let without = table_with(SEPARATE, &[], &[30.0], 1, None, "");
    assert_eq!(table_size(&without).0, 50.0);
    assert_eq!(table_size(&with_group).0, 50.0);
}

#[test]
fn the_span_of_a_group_with_columns_is_ignored_even_when_a_column_has_no_box() {
    let hidden = "display:none";
    let fixture = table_with(
        SEPARATE,
        &[Column::SpannedGroup(GROUP, 3, vec![hidden])],
        &[30.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&fixture).0, 50.0);
}

#[test]
fn a_table_whose_columns_all_collapse_keeps_the_outer_halves_of_the_cells_borders() {
    let table_css = "display:table;border-collapse:collapse;border:4px solid black";
    let fixture = table_with(
        table_css,
        &[Column::Group(COLLAPSED_GROUP, vec![COL, COL])],
        &[30.0, 40.0],
        1,
        None,
        "border:10px solid black",
    );
    // The borders resolve over the whole grid, so the cells' 10px borders
    // still win the table's edges, and their outer halves remain: Chromium
    // 158 makes the table 10px wide.
    assert_eq!(table_size(&fixture).0, 10.0);
}

#[test]
fn a_vertical_table_takes_its_collapsed_columns_out_of_its_height() {
    let fixture = table_with(
        "display:table;writing-mode:vertical-rl;border-spacing:10px",
        &[Column::Col(COL, None), Column::Col(COLLAPSED_COL, None)],
        &[30.0, 40.0],
        1,
        None,
        "",
    );
    let shown = fixture.doc.nodes[fixture.cells[0][0]].layout;
    let collapsed = fixture.doc.nodes[fixture.cells[0][1]].layout;
    assert_eq!(collapsed.size.height, 0.0);
    assert!(fixture.doc.nodes[fixture.cells[0][1]].clips_collapsed_table_span);
    // One column shows, with the spacing above and below it.
    assert_eq!(table_size(&fixture).1, shown.size.height + 20.0);
}

#[test]
fn a_column_group_without_columns_sizes_the_columns_it_stands_for() {
    // The two 50px group columns and the 10px cell share the 160px room
    // proportionally after their authored widths have been assigned.
    let fixture = table_with(
        FIXED,
        &[Column::EmptyGroup(
            "display:table-column-group;width:50px",
            Some(2),
        )],
        &[10.0, 10.0, 10.0],
        1,
        None,
        "",
    );
    let cells = &fixture.cells[0];
    let share = 160.0 * 50.0 / 110.0;
    assert!((column_box(&fixture.doc, cells[0]).1 - share).abs() < 0.02);
    assert!((column_box(&fixture.doc, cells[1]).0 - (20.0 + share)).abs() < 0.02);
    assert!((column_box(&fixture.doc, cells[1]).1 - share).abs() < 0.02);
}

#[test]
fn a_collapsed_column_under_display_contents_collapses() {
    let fixture = table_with(
        SEPARATE,
        &[
            Column::Col(COL, None),
            Column::Contents(vec![Column::Col(COLLAPSED_COL, None)]),
            Column::Col(COL, None),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "",
    );
    // Same as the middle `<col>` collapsing as a direct child of the table.
    assert_eq!(table_size(&fixture), (110.0, 40.0));
    let cells = &fixture.cells[0];
    assert_eq!(column_box(&fixture.doc, cells[0]), (10.0, 30.0));
    assert_eq!(column_box(&fixture.doc, cells[1]).1, 0.0);
    assert_eq!(column_box(&fixture.doc, cells[2]), (50.0, 50.0));
}

#[test]
fn a_column_group_under_display_contents_collapses_its_columns() {
    let fixture = table_with(
        SEPARATE,
        &[
            Column::Contents(vec![Column::Group(COLLAPSED_GROUP, vec![COL, COL])]),
            Column::Col(COL, None),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&fixture).0, 70.0);
    assert_eq!(column_box(&fixture.doc, fixture.cells[0][2]), (10.0, 50.0));
}

#[test]
fn a_column_under_display_contents_in_a_group_collapses() {
    let fixture = table_with(
        SEPARATE,
        &[
            Column::GroupWithContents(COLLAPSED_GROUP, None, vec![COL, COL]),
            Column::Col(COL, None),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&fixture).0, 70.0);
}

#[test]
fn column_widths_under_display_contents_size_a_fixed_table() {
    // The `<col>` widths reach the fixed table layout through the wrapper
    // and share the 170px room in their authored 50:70 ratio.
    let fixture = table_with(
        FIXED,
        &[Column::Contents(vec![
            Column::Col("display:table-column;width:50px", None),
            Column::Col("display:table-column;width:70px", None),
        ])],
        &[10.0, 10.0],
        1,
        None,
        "",
    );
    let cells = &fixture.cells[0];
    assert!((column_box(&fixture.doc, cells[0]).1 - 70.83).abs() < 0.02);
    assert!((column_box(&fixture.doc, cells[1]).1 - 99.17).abs() < 0.02);
}

#[test]
fn nested_display_contents_keep_the_grid_order_of_columns() {
    // The collapsed column is the second one in grid order, behind a
    // `display: contents` that itself sits behind another.
    let fixture = table_with(
        SEPARATE,
        &[
            Column::Col(COL, None),
            Column::Contents(vec![Column::Contents(vec![
                Column::Col(COLLAPSED_COL, None),
                Column::Col(COL, None),
            ])]),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&fixture).0, 110.0);
    assert_eq!(column_box(&fixture.doc, fixture.cells[0][2]), (50.0, 50.0));
}

#[test]
fn a_column_group_holding_only_an_empty_display_contents_stands_for_its_span() {
    // The wrapper makes no box and holds no column, so the group still
    // stands for its own `span` columns, collapsed here.
    let fixture = table_with(
        SEPARATE,
        &[
            Column::GroupWithContents(COLLAPSED_GROUP, Some(2), vec![]),
            Column::Col(COL, None),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&fixture).0, 70.0);
    assert_eq!(column_box(&fixture.doc, fixture.cells[0][2]), (10.0, 50.0));
}

#[test]
fn a_comment_among_the_columns_makes_no_column() {
    let fixture = table_with(
        SEPARATE,
        &[
            Column::Col(COL, None),
            Column::Comment,
            Column::Contents(vec![Column::Comment, Column::Col(COLLAPSED_COL, None)]),
            Column::Col(COL, None),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&fixture), (110.0, 40.0));
    assert_eq!(column_box(&fixture.doc, fixture.cells[0][2]), (50.0, 50.0));
}

#[test]
fn columns_under_an_element_that_is_never_rendered_make_no_column() {
    // The `<template>` is `display: contents` by author CSS, but it and its
    // subtree stay out of the table, so its collapsed column is no column.
    let fixture = table_with(
        SEPARATE,
        &[
            Column::Col(COL, None),
            Column::NeverRendered(vec![Column::Col(COLLAPSED_COL, None)]),
            Column::Col(COL, None),
        ],
        &[30.0, 40.0, 50.0],
        1,
        None,
        "",
    );
    assert_eq!(table_size(&fixture).0, 160.0);
    assert_eq!(column_box(&fixture.doc, fixture.cells[0][1]), (50.0, 40.0));
}
