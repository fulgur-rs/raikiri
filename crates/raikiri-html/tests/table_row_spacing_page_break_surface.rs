//! A page break in the vertical border spacing of a table cuts that spacing,
//! as Chromium does: the spacing never opens a page of its own, a row below
//! a page edge in it starts the page, and the spacing below the last row
//! gives way to the table's block-end border at the page end.

use raikiri_html::{
    DocumentLayout, LayoutOptions, LayoutStatus, NodeId, PaintRect, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

fn lay_out(body: &str) -> DocumentLayout {
    let resources = RenderResources::new();
    let html = format!(
        "<!doctype html><style>@page{{size:200px 100px;margin:0}}body{{margin:0}}td{{padding:0}}p{{margin:0;height:10px}}</style>{body}"
    );
    let doc = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(result) = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("layout must complete")
    };
    result
}

/// A row of `height` px whose cell has the id `id`.
fn row(id: &str, height: u32) -> String {
    format!("<tr><td id='{id}'><div style='width:50px;height:{height}px'></div></td></tr>")
}

fn find_by_id(node: NodeId, dom: &raikiri_html::DomView<'_>, id: &str) -> Option<NodeId> {
    if dom.attr(node, "id") == Some(id) {
        return Some(node);
    }
    dom.children(node)
        .find_map(|child| find_by_id(child, dom, id))
}

fn rect(document: &DocumentLayout, id: &str, page_index: u32) -> PaintRect {
    let page = document.page(page_index).unwrap();
    let dom = page.dom();
    let node = find_by_id(dom.root(), &dom, id).unwrap();
    page.fragments()
        .find(|fragment| fragment.node() == node)
        .unwrap_or_else(|| panic!("{id} must occur on page {page_index}"))
        .rect()
}

fn occurs(document: &DocumentLayout, id: &str, page_index: u32) -> bool {
    let page = document.page(page_index).unwrap();
    let dom = page.dom();
    let node = find_by_id(dom.root(), &dom, id).unwrap();
    page.fragments().any(|fragment| fragment.node() == node)
}

#[test]
fn spacing_below_the_last_row_opens_no_page() {
    // Two 40px rows with 10px spacing end at 100px; the spacing below them
    // would end at 110px.
    let document = lay_out(&format!(
        "<table id='t' style='border-spacing:0 10px'>{}{}</table>",
        row("a", 40),
        row("b", 40)
    ));
    assert_eq!(document.page_count(), 1);
    assert_eq!(rect(&document, "a", 0).y, 10.0);
    assert_eq!(rect(&document, "b", 0).y, 60.0);
    let table = rect(&document, "t", 0);
    assert_eq!((table.y, table.height), (0.0, 100.0));
}

#[test]
fn content_after_the_table_starts_the_next_page_at_its_top() {
    let document = lay_out(&format!(
        "<table style='border-spacing:0 10px'>{}{}</table><p id='p'></p>",
        row("a", 40),
        row("b", 40)
    ));
    assert_eq!(document.page_count(), 2);
    assert_eq!(rect(&document, "p", 1).y, 0.0);
    // Wider spacing below a row that ends inside the page is cut too.
    let document = lay_out(&format!(
        "<div style='height:80px'></div><table style='border-spacing:0 30px'>{}</table><p id='p'></p>",
        row("a", 50)
    ));
    assert_eq!(document.page_count(), 3);
    assert_eq!(rect(&document, "a", 1).y, 30.0);
    assert_eq!(rect(&document, "p", 2).y, 0.0);
}

#[test]
fn a_row_below_a_page_edge_in_the_spacing_starts_the_page() {
    let rows = format!("{}{}{}", row("a", 40), row("b", 40), row("c", 40));
    let document = lay_out(&format!(
        "<table id='t' style='border-spacing:0 10px'>{rows}</table><p id='p'></p>"
    ));
    assert_eq!(document.page_count(), 2);
    assert_eq!(rect(&document, "b", 0).y, 60.0);
    assert_eq!(rect(&document, "c", 1).y, 0.0);
    // The spacing below the last row stays where the page has room for it.
    let table = rect(&document, "t", 1);
    assert_eq!((table.y, table.height), (0.0, 50.0));
    assert_eq!(rect(&document, "p", 1).y, 50.0);

    // The row group that the row starts goes up with it.
    let document = lay_out(&format!(
        "<table style='border-spacing:0 10px'><tbody>{}{}</tbody><tbody id='g'>{}</tbody></table>",
        row("a", 40),
        row("b", 40),
        row("c", 40)
    ));
    assert_eq!(rect(&document, "c", 1).y, 0.0);
    let group = rect(&document, "g", 1);
    assert_eq!((group.y, group.height), (0.0, 40.0));
}

#[test]
fn the_spacing_below_the_last_row_gives_way_to_the_bottom_border() {
    // The last row ends at 90px: its 4px border fits after it, so the 10px
    // spacing shrinks to 6px rather than moving the row to the next page.
    let document = lay_out(&format!(
        "<table id='t' style='border-spacing:0 10px;border-bottom:4px solid'>{}{}</table><p id='p'></p>",
        row("a", 40),
        row("b", 30)
    ));
    assert_eq!(document.page_count(), 2);
    assert_eq!(rect(&document, "b", 0).y, 60.0);
    let table = rect(&document, "t", 0);
    assert_eq!((table.y, table.height), (0.0, 100.0));
    assert!(!occurs(&document, "t", 1));
    assert_eq!(rect(&document, "p", 1).y, 0.0);

    // When the border does not fit after the row either, the row moves.
    let document = lay_out(&format!(
        "<table style='border-spacing:0 10px;border-bottom:5px solid'>{}{}</table>",
        row("a", 40),
        row("b", 40)
    ));
    assert_eq!(rect(&document, "b", 1).y, 0.0);
}

#[test]
fn the_first_row_takes_the_spacing_above_it_to_the_next_page() {
    // The table starts at 95px and its first row at 105px: the page edge
    // falls in the spacing above the row, which goes along with the row.
    let document = lay_out(&format!(
        "<div style='height:95px'></div><table style='border-spacing:0 10px'>{}</table><p id='p'></p>",
        row("a", 30)
    ));
    assert_eq!(rect(&document, "a", 1).y, 10.0);
    assert_eq!(rect(&document, "p", 1).y, 50.0);
    // So do the table's top border and the spacing below it.
    let document = lay_out(&format!(
        "<div style='height:90px'></div><table id='t' style='border-spacing:0 10px;border-top:3px solid'>{}</table>",
        row("a", 30)
    ));
    assert_eq!(rect(&document, "a", 1).y, 13.0);
    let table = rect(&document, "t", 1);
    assert_eq!(table.y, 0.0);
}

#[test]
fn the_edges_of_a_block_around_the_table_take_the_spacing_along() {
    // The last row ends at 90px. The 10px spacing below it and the 5px
    // bottom padding of the block around the table do not fit, so the row
    // moves to the next page with both, as in Chromium.
    let document = lay_out(&format!(
        "<div id='w' style='padding-bottom:5px'><table style='border-spacing:0 10px'>{}{}</table></div><p id='p'></p>",
        row("a", 30),
        row("b", 40)
    ));
    assert_eq!(rect(&document, "b", 1).y, 0.0);
    let wrapper = rect(&document, "w", 1);
    assert_eq!((wrapper.y, wrapper.height), (0.0, 55.0));
    assert_eq!(rect(&document, "p", 1).y, 55.0);
}

#[test]
fn a_row_spanned_from_the_row_above_keeps_the_spacing() {
    // The spanning cell stays where its own row put it, so the row it
    // spans keeps the spacing above it.
    let document = lay_out(
        "<table style='border-spacing:0 10px'><tr><td id='s' rowspan='2'><div style='height:10px'></div></td>\
         <td><div style='width:50px;height:85px'></div></td></tr>\
         <tr><td id='b'><div style='width:50px;height:20px'></div></td></tr></table>",
    );
    assert_eq!(rect(&document, "b", 1).y, 5.0);
    assert_eq!(rect(&document, "s", 1).height, 25.0);
}

#[test]
fn an_inline_table_keeps_the_spacing_on_its_line() {
    // The line holds the inline table whole, the spacing below its last row
    // included, as in Chromium.
    let document = lay_out(&format!(
        "<div><table style='display:inline-table;vertical-align:top;border-spacing:0 10px'>{}{}</table></div><p id='p'></p>",
        row("a", 40),
        row("b", 40)
    ));
    assert_eq!(document.page_count(), 2);
    assert_eq!(rect(&document, "p", 1).y, 10.0);
}

#[test]
fn a_block_of_fixed_height_around_the_table_keeps_its_height() {
    // The table gives up the spacing below its last row at the page end; the
    // block around it keeps its own height.
    let document = lay_out(&format!(
        "<div id='w' style='height:150px'><table id='t' style='border-spacing:0 10px'>{}{}</table></div><p id='p'></p>",
        row("a", 40),
        row("b", 40)
    ));
    assert_eq!(document.page_count(), 2);
    let table = rect(&document, "t", 0);
    assert_eq!((table.y, table.height), (0.0, 100.0));
    assert!(!occurs(&document, "t", 1));
    assert_eq!(rect(&document, "w", 1).height, 50.0);
    assert_eq!(rect(&document, "p", 1).y, 50.0);
}

#[test]
fn a_table_with_a_caption_above_cuts_the_spacing_too() {
    let document = lay_out(&format!(
        "<table id='t' style='border-spacing:0 10px'><caption><div style='height:10px'></div></caption>{}{}</table><p id='p'></p>",
        row("a", 30),
        row("b", 40)
    ));
    assert_eq!(document.page_count(), 2);
    assert_eq!(rect(&document, "b", 0).y, 60.0);
    let table = rect(&document, "t", 0);
    // The table box below the caption ends with the page.
    assert_eq!((table.y, table.height), (10.0, 90.0));
    assert_eq!(rect(&document, "p", 1).y, 0.0);
}

#[test]
fn rows_of_a_css_table_cut_the_spacing_too() {
    // Rows straight inside a `display: table` box, beside a hidden row
    // group.
    let cell = |id: &str| {
        format!(
            "<div style='display:table-row'><div id='{id}' style='display:table-cell'><div style='width:50px;height:40px'></div></div></div>"
        )
    };
    let document = lay_out(&format!(
        "<div style='display:table;border-spacing:0 10px'>{}{}<div style='display:none'></div><div style='display:table-row-group'></div>{}</div><p id='p'></p>",
        cell("a"),
        cell("b"),
        cell("c")
    ));
    assert_eq!(document.page_count(), 2);
    assert_eq!(rect(&document, "c", 1).y, 0.0);
    assert_eq!(rect(&document, "p", 1).y, 50.0);
}

#[test]
fn a_floated_table_keeps_the_flow_beside_it_in_place() {
    // Nothing follows a float in the flow, so the spacing it keeps or cuts
    // moves none of the blocks after it.
    let document = lay_out(&format!(
        "<table style='float:left;border-spacing:0 10px'>{}{}</table><p id='p'></p><p id='q'></p>",
        row("a", 40),
        row("b", 40)
    ));
    assert_eq!(rect(&document, "p", 0).y, 0.0);
    assert_eq!(rect(&document, "q", 0).y, 10.0);
    // Nor does a table inside a float.
    let document = lay_out(&format!(
        "<div style='float:left'><table style='border-spacing:0 10px'>{}{}</table></div><p id='p'></p><p id='q'></p>",
        row("a", 40),
        row("b", 40)
    ));
    assert_eq!(rect(&document, "p", 0).y, 0.0);
    assert_eq!(rect(&document, "q", 0).y, 10.0);
}
