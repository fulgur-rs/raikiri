//! A table row or a grid item that holds lines, in a multi-column container
//! whose stream slices the table or grid: where a column end would cut it
//! inside a line, or with fewer lines above the cut than `orphans` asks for,
//! it moves to the next column whole, with what follows it; where the column
//! end falls between its lines, the column end cuts it there. The values are
//! the ones Chromium gives for the same documents.

use crate::multicol_flex_forced_break_surface::expect;

/// Only one line of the last row fits in the first column, fewer than `orphans` asks for, so the row moves to the next column whole.
#[test]
fn a_row_where_fewer_lines_than_orphans_fit_moves_to_the_next_column() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:auto'><table id=f style='border-spacing:0;width:20px'><tr id=r1><td style='padding:0'>aa aa aa</td></tr><tr id=r2><td style='padding:0'>aa aa aa</td></tr><tr id=r3><td style='padding:0'>aa aa aa</td></tr><tr id=r4><td style='padding:0'>aa aa aa</td></tr></table></div>",
        &[
            ("f", &[(0, 0, 20, 100), (100, 0, 20, 30)]),
            ("r1", &[(0, 0, 20, 30)]),
            ("r2", &[(0, 30, 20, 30)]),
            ("r3", &[(0, 60, 20, 30)]),
            ("r4", &[(100, 0, 20, 30)]),
        ],
    );
}

/// Two lines of the last row fit in the first column, so the column end cuts the row between its lines, and the box after the table follows the cut row.
#[test]
fn a_column_end_between_lines_cuts_the_row() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:auto'><table id=f style='border-spacing:0;width:20px'><tr id=r1><td style='padding:0'>aa aa aa aa</td></tr><tr id=r2><td style='padding:0'>aa aa aa aa</td></tr><tr id=r3><td style='padding:0'>aa aa aa aa</td></tr></table><div id=o1 style='height:30px'></div></div>",
        &[
            ("f", &[(0, 0, 20, 100), (100, 0, 20, 20)]),
            ("r1", &[(0, 0, 20, 40)]),
            ("r2", &[(0, 40, 20, 40)]),
            ("r3", &[(0, 80, 20, 20), (100, 0, 20, 20)]),
            ("o1", &[(100, 20, 100, 30)]),
        ],
    );
}

/// The column end falls inside the second line of the last row, below its padding and first line, so the row moves whole.
#[test]
fn a_column_end_inside_a_line_moves_the_row() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:auto'><table id=f style='border-spacing:0;width:30px'><tr id=r1><td style='padding:5px'>aa aa aa</td></tr><tr id=r2><td style='padding:5px'>aa aa aa</td></tr><tr id=r3><td style='padding:5px'>aa aa aa</td></tr></table></div>",
        &[
            ("f", &[(0, 0, 30, 100), (100, 0, 30, 40)]),
            ("r1", &[(0, 0, 30, 40)]),
            ("r2", &[(0, 40, 30, 40)]),
            ("r3", &[(100, 0, 30, 40)]),
        ],
    );
}

/// Balanced columns cut a row between its lines where two of them fit.
#[test]
fn balanced_columns_share_the_rows_of_lines() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:balance'><table id=f style='border-spacing:0;width:20px'><tr id=r1><td style='padding:0'>aa aa aa</td></tr><tr id=r2><td style='padding:0'>aa aa aa</td></tr><tr id=r3><td style='padding:0'>aa aa aa</td></tr><tr id=r4><td style='padding:0'>aa aa aa</td></tr><tr id=r5><td style='padding:0'>aa aa</td></tr></table></div>",
        &[
            ("f", &[(0, 0, 20, 50), (100, 0, 20, 50), (200, 0, 20, 50)]),
            ("r1", &[(0, 0, 20, 30)]),
            ("r2", &[(0, 30, 20, 20), (100, 0, 20, 10)]),
            ("r3", &[(100, 10, 20, 30)]),
            ("r4", &[(200, 0, 20, 30)]),
            ("r5", &[(200, 30, 20, 20)]),
        ],
    );
}

/// A row taller than a column is cut between its lines.
#[test]
fn a_row_taller_than_a_column_is_cut_between_its_lines() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:auto'><table id=f style='border-spacing:0;width:20px'><tr id=r1><td style='padding:0'>aa aa aa</td></tr><tr id=r2><td style='padding:0'>aa aa aa aa aa aa aa aa aa aa aa aa</td></tr><tr id=r3><td style='padding:0'>aa aa</td></tr></table></div>",
        &[
            ("f", &[(0, 0, 20, 100), (100, 0, 20, 70)]),
            ("r1", &[(0, 0, 20, 30)]),
            ("r2", &[(0, 30, 20, 70), (100, 0, 20, 50)]),
            ("r3", &[(100, 50, 20, 20)]),
        ],
    );
}

/// A row that starts a row group moves the group, below a caption that stays.
#[test]
fn rows_of_lines_in_row_groups_and_below_a_caption() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:auto'><table id=f style='border-spacing:0;width:20px'><caption id=cap style='height:10px'></caption><tbody><tr id=r1><td style='padding:0'>aa aa aa aa</td></tr><tr id=r2><td style='padding:0'>aa aa aa aa</td></tr></tbody><tbody id=g2><tr id=r3><td style='padding:0'>aa aa aa</td></tr><tr id=r4><td style='padding:0'>aa</td></tr></tbody></table></div>",
        &[
            ("r1", &[(0, 10, 20, 40)]),
            ("r2", &[(0, 50, 20, 40)]),
            ("g2", &[(100, 0, 20, 40)]),
            ("r3", &[(100, 0, 20, 30)]),
            ("r4", &[(100, 30, 20, 10)]),
        ],
    );
}

/// Grid rows of lines move or are cut as table rows are, with the items beside them.
#[test]
fn a_grid_row_of_lines_moves_or_is_cut_like_a_table_row() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:auto'><div id=f style='display:grid;grid-template-columns:20px 20px;align-items:start'><div id=a>aa aa aa aa</div><div id=b>x</div><div id=c>aa aa aa aa aa</div><div id=d>y</div><div id=e>aa aa aa</div><div id=e2>z</div></div></div>",
        &[
            ("f", &[(0, 0, 100, 100), (100, 0, 100, 30)]),
            ("a", &[(0, 0, 20, 40)]),
            ("b", &[(20, 0, 20, 10)]),
            ("c", &[(0, 40, 20, 50)]),
            ("d", &[(20, 40, 20, 10)]),
            ("e", &[(100, 0, 20, 30)]),
            ("e2", &[(120, 0, 20, 10)]),
        ],
    );
}

/// Balanced columns share grid rows of lines as they share table rows.
#[test]
fn balanced_columns_share_the_grid_rows_of_lines() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:balance'><div id=f style='display:grid;grid-template-columns:20px'><div id=a>aa aa aa</div><div id=c>aa aa aa</div><div id=e>aa aa aa</div><div id=e3>aa aa aa</div><div id=e4>aa aa</div></div></div>",
        &[
            (
                "f",
                &[(0, 0, 100, 50), (100, 0, 100, 50), (200, 0, 100, 50)],
            ),
            ("a", &[(0, 0, 20, 30)]),
            ("c", &[(0, 30, 20, 20), (100, 0, 20, 10)]),
            ("e", &[(100, 10, 20, 30)]),
            ("e3", &[(200, 0, 20, 30)]),
            ("e4", &[(200, 30, 20, 20)]),
        ],
    );
}

/// A grid row of a length is cut below its one line, as a box with no lines is.
#[test]
fn a_grid_row_of_a_length_is_cut_below_its_lines() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:auto'><div id=f style='display:grid;grid-template-rows:30px 40px 40px'><div id=a>aa</div><div id=c>bb</div><div id=e>cc</div></div></div>",
        &[
            ("f", &[(0, 0, 100, 100), (100, 0, 100, 10)]),
            ("a", &[(0, 0, 100, 30)]),
            ("c", &[(0, 30, 100, 40)]),
            ("e", &[(0, 70, 100, 30), (100, 0, 100, 10)]),
        ],
    );
}

/// An item whose parent is `display: contents` is an item of the grid all the same.
#[test]
fn an_item_in_display_contents_moves_with_its_row() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:auto'><div id=f style='display:grid;grid-template-columns:20px'><div id=a>aa aa aa aa</div><div id=c>aa aa aa aa aa</div><div style='display:contents'><div id=e>aa aa aa</div></div></div></div>",
        &[
            ("f", &[(0, 0, 100, 100), (100, 0, 100, 30)]),
            ("a", &[(0, 0, 20, 40)]),
            ("c", &[(0, 40, 20, 50)]),
            ("e", &[(100, 0, 20, 30)]),
        ],
    );
}

/// Lines that overflow a grid item of a height of its own lie outside the
/// pieces of the item, so the grid keeps the other strategies.
#[test]
fn lines_past_an_item_keep_the_grid_with_the_other_strategies() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:auto'><div id=f style='display:grid;grid-template-columns:20px'><div id=a style='height:10px'>aa aa aa</div><div id=b>aa aa aa aa</div></div></div>",
        &[("a", &[(0, 0, 20, 10)]), ("b", &[(0, 10, 20, 40)])],
    );
}

/// The column end falls between two paragraphs of a grid item, below all lines of the first, so the column end cuts the item there: a paragraph wholly below the cut needs no lines above it.
#[test]
fn a_column_end_between_paragraphs_cuts_the_item() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:auto'><div id=f style='display:grid;grid-template-columns:20px'><div id=a><div id=s style='height:70px'></div><div id=p1>aa aa aa</div><div id=p2>aa aa aa</div></div></div></div>",
        &[
            ("f", &[(0, 0, 100, 100), (100, 0, 100, 30)]),
            ("a", &[(0, 0, 20, 100), (100, 0, 20, 30)]),
            ("p1", &[(0, 70, 20, 30)]),
            ("p2", &[(100, 0, 20, 30)]),
        ],
    );
}

/// The same cut between the paragraphs of a table cell cuts its row there.
#[test]
fn a_column_end_between_paragraphs_cuts_the_row() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:auto'><table id=f style='border-spacing:0;width:20px'><tr id=r><td style='padding:0'><div id=s style='height:70px'></div><div id=p1>aa aa aa</div><div id=p2>aa aa aa</div></td></tr></table></div>",
        &[
            ("f", &[(0, 0, 20, 100), (100, 0, 20, 30)]),
            ("r", &[(0, 0, 20, 100), (100, 0, 20, 30)]),
            ("p1", &[(0, 70, 20, 30)]),
            ("p2", &[(100, 0, 20, 30)]),
        ],
    );
}

/// The column end falls below a box of the item that holds no lines and above its only paragraph, so the column end cuts the item there.
#[test]
fn a_column_end_after_a_box_above_the_lines_cuts_the_item() {
    expect(
        "<div style='columns:4;column-gap:0;width:400px;height:100px;column-fill:auto'><div id=f style='display:grid;grid-template-columns:20px'><div id=a style='height:60px'>aa</div><div id=b><div id=s style='height:40px'></div><div id=p2>aa aa aa</div></div></div></div>",
        &[
            ("f", &[(0, 0, 100, 100), (100, 0, 100, 30)]),
            ("a", &[(0, 0, 20, 60)]),
            ("b", &[(0, 60, 20, 40), (100, 0, 20, 30)]),
            ("p2", &[(100, 0, 20, 30)]),
        ],
    );
}
