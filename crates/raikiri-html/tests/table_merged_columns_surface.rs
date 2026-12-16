//! Table columns that no cell starts in, sized as Chromium sizes them.

use raikiri_html::{
    DocumentLayout, FontCollectionBuilder, LayoutOptions, LayoutStatus, NodeId, RenderResources,
    layout, parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

fn lay_out(table: &str) -> DocumentLayout {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:800px 600px;margin:0}}\
         body{{margin:0;font:10px/10px Ahem}}</style><body>{table}</body>"
    );
    let document = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(result) = layout(
        &document,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("layout must complete")
    };
    result
}

fn elements(node: NodeId, dom: &raikiri_html::DomView<'_>, tag: &str, out: &mut Vec<NodeId>) {
    if dom.local_name(node) == Some(tag) {
        out.push(node);
    }
    for child in dom.children(node) {
        elements(child, dom, tag, out);
    }
}

/// `table` with two cells in its first row: the table's width and the `x`
/// and width of each of those cells.
fn widths(table: &str) -> (f32, [(f32, f32); 2]) {
    let document = lay_out(table);
    let page = document.page(0).unwrap();
    let dom = page.dom();
    let rect = |node| {
        page.fragments()
            .find(|fragment| fragment.node() == node)
            .unwrap()
            .rect()
    };
    let (mut tables, mut cells) = (Vec::new(), Vec::new());
    elements(dom.root(), &dom, "table", &mut tables);
    elements(dom.root(), &dom, "td", &mut cells);
    let cell = |index: usize| {
        let rect = rect(cells[index]);
        (rect.x, rect.width)
    };
    (rect(tables[0]).width, [cell(0), cell(1)])
}

const TABLE: &str = "<table border=1 cellspacing=10>";

#[test]
fn columns_without_cells_or_a_width_leave_the_table_with_their_spacing() {
    // Each table has two cells in its first row; the values are Chromium's.
    let narrow = [(11.0, 14.0), (35.0, 14.0)];
    let wide = [(11.0, 100.0), (121.0, 100.0)];
    for (columns, rows, expected) in [
        // A length or a percentage keeps a column without cells.
        ("<col style='width:100px'>", "", (452.0, wide)),
        ("<col style='width:1px'>", "", (82.0, narrow)),
        ("<col style='width:10%'>", "", (87.0, narrow)),
        // Nothing else does: `auto`, zero, a `min-width` or a `max-width`.
        ("<col>", "", (60.0, narrow)),
        ("<col style='width:0'>", "", (60.0, narrow)),
        ("<col style='width:0%'>", "", (60.0, narrow)),
        ("<col style='min-width:150px'>", "", (60.0, narrow)),
        ("<col style='max-width:40px'>", "", (60.0, narrow)),
        // A kept column takes its `min-width`, and `max-width` does nothing.
        (
            "<col style='width:100px;min-width:150px'>",
            "",
            (380.0, narrow),
        ),
        ("<col style='max-width:0;width:100px'>", "", (452.0, wide)),
        // A cell that spans past the last column does not add one.
        ("", "<tr><td colspan=3>3</td></tr>", (60.0, narrow)),
    ] {
        let cols = if columns.is_empty() {
            String::new()
        } else {
            let own = if expected.1 == wide {
                "<col style='width:100px'><col style='width:100px'>"
            } else {
                "<col><col>"
            };
            format!("<colgroup>{own}{columns}{columns}</colgroup>")
        };
        let markup = format!("{TABLE}{cols}<tr><td>1</td><td>2</td></tr>{rows}</table>");
        assert_eq!(widths(&markup), expected, "{markup}");
    }
}

#[test]
fn a_merged_column_between_kept_ones_takes_its_spacing_along() {
    let markup = format!(
        "{TABLE}<colgroup><col><col><col><col style='width:100px'></colgroup>\
         <tr><td>1</td><td>2</td></tr></table>"
    );
    assert_eq!(widths(&markup), (170.0, [(11.0, 14.0), (35.0, 14.0)]));
}

#[test]
fn a_wide_table_shares_its_width_among_the_columns_it_keeps() {
    for (table, expected) in [
        (
            "<table border=1 cellspacing=10 style='width:300px'>\
             <colgroup><col><col><col><col></colgroup>",
            (300.0, [(11.0, 134.0), (155.0, 134.0)]),
        ),
        // The fixed table layout keeps every column.
        (
            "<table border=1 cellspacing=10 style='table-layout:fixed;width:400px'>\
             <colgroup><col><col><col><col></colgroup>",
            (400.0, [(11.0, 87.0), (108.0, 87.0)]),
        ),
    ] {
        let markup = format!("{table}<tr><td>1</td><td>2</td></tr></table>");
        assert_eq!(widths(&markup), expected, "{markup}");
    }
}
