use super::*;

/// A block child `block` long.
fn block(block: f32) -> Item {
    Item {
        child: 0,
        size: Size {
            width: 50.0,
            height: block,
        },
        block,
        margin: Edges::default(),
        block_margins: (0.0, 0.0),
        break_before: false,
        break_after: false,
        avoid_inside: false,
        monolithic: false,
        lines: None,
        end_edge: 0.0,
        orphans: 1,
        widows: 1,
        spanner: false,
        float: None,
        wrapper: None,
        nested: None,
    }
}

/// A spanner `block` long.
fn spanner(block: f32) -> Item {
    Item {
        spanner: true,
        ..self::block(block)
    }
}

/// Rows of two columns `height` long with a gap of `gap`, that wrap.
fn wrapping(height: Option<f32>, gap: f32) -> Rows {
    Rows {
        count: 2,
        height,
        wrap: true,
        gap,
        fills: false,
        outer: None,
    }
}

/// The item, the column within its row, the start of the row and the size
/// of each piece.
fn pieces(arrangement: &Arrangement) -> Vec<(usize, usize, f32, f32)> {
    arrangement
        .placed
        .iter()
        .map(|placed| {
            (
                placed.piece.item,
                placed.piece.column,
                placed.start,
                placed.piece.size,
            )
        })
        .collect()
}

#[test]
fn content_wraps_into_rows_a_gap_apart() {
    let arrangement = arrange(&[block(100.0)], wrapping(Some(20.0), 10.0));
    assert_eq!(
        pieces(&arrangement),
        [
            (0, 0, 0.0, 20.0),
            (0, 1, 0.0, 20.0),
            (0, 0, 30.0, 20.0),
            (0, 1, 30.0, 20.0),
            // The last row balances what is left.
            (0, 0, 60.0, 10.0),
            (0, 1, 60.0, 10.0),
        ]
    );
    // The container ends with the last row, at its full height.
    assert_eq!(arrangement.end, 80.0);
    let rows: Vec<_> = arrangement
        .rows
        .iter()
        .map(|row| (row.start, row.length, row.first_column, row.columns))
        .collect();
    assert_eq!(
        rows,
        [(0.0, 20.0, 0, 2), (30.0, 20.0, 2, 2), (60.0, 10.0, 4, 2)]
    );
}

#[test]
fn the_last_row_fills_its_columns_in_turn_with_column_fill_auto() {
    let rows = Rows {
        fills: true,
        outer: None,
        ..wrapping(Some(20.0), 10.0)
    };
    let arrangement = arrange(&[block(50.0)], rows);
    assert_eq!(
        pieces(&arrangement),
        [(0, 0, 0.0, 20.0), (0, 1, 0.0, 20.0), (0, 0, 30.0, 10.0),]
    );
    assert_eq!(arrangement.end, 50.0);
}

#[test]
fn a_spanner_that_overflows_its_row_pushes_the_content_to_the_next_row() {
    // A spanner at the start of a row stays there however long it is, and
    // the content after it, in the gap below the row, starts the next row.
    let arrangement = arrange(&[spanner(50.0), block(80.0)], wrapping(Some(40.0), 20.0));
    assert_eq!(
        pieces(&arrangement),
        [(0, 0, 0.0, 50.0), (1, 0, 60.0, 40.0), (1, 1, 60.0, 40.0)]
    );
    assert_eq!(arrangement.end, 100.0);
}

#[test]
fn a_spanner_that_the_rest_of_a_row_does_not_hold_starts_the_next_row() {
    let arrangement = arrange(
        &[block(20.0), spanner(25.0), block(60.0)],
        wrapping(Some(20.0), 10.0),
    );
    assert_eq!(
        pieces(&arrangement),
        [
            // The content before a spanner balances.
            (0, 0, 0.0, 10.0),
            (0, 1, 0.0, 10.0),
            (1, 0, 30.0, 25.0),
            (2, 0, 60.0, 20.0),
            (2, 1, 60.0, 20.0),
            (2, 0, 90.0, 10.0),
            (2, 1, 90.0, 10.0),
        ]
    );
    assert_eq!(arrangement.end, 110.0);
}

#[test]
fn content_after_a_spanner_goes_on_in_the_room_of_its_row() {
    let arrangement = arrange(
        &[block(10.0), spanner(5.0), block(30.0)],
        wrapping(Some(20.0), 10.0),
    );
    assert_eq!(
        pieces(&arrangement),
        [
            (0, 0, 0.0, 5.0),
            (0, 1, 0.0, 5.0),
            (1, 0, 5.0, 5.0),
            (2, 0, 10.0, 10.0),
            (2, 1, 10.0, 10.0),
            (2, 0, 30.0, 5.0),
            (2, 1, 30.0, 5.0),
        ]
    );
}

#[test]
fn content_that_finds_its_row_full_starts_the_next_row() {
    // The spanner ends right at the end of the first row.
    let arrangement = arrange(
        &[block(10.0), spanner(15.0), block(20.0)],
        wrapping(Some(20.0), 10.0),
    );
    assert_eq!(arrangement.placed[2].start, 5.0);
    assert_eq!(arrangement.placed[3].start, 30.0);
}

#[test]
fn the_margins_of_adjoining_spanners_collapse() {
    let mut first = spanner(10.0);
    first.block_margins = (0.0, 8.0);
    let mut second = spanner(10.0);
    second.block_margins = (5.0, 0.0);
    let arrangement = arrange(&[first, second], wrapping(Some(100.0), 10.0));
    assert_eq!(arrangement.placed[1].start, 10.0);
    assert_eq!(arrangement.placed[1].piece.top, 8.0);
    assert_eq!(arrangement.rows[1].length, 18.0);
}

#[test]
fn a_container_that_does_not_wrap_adds_columns_to_its_one_row() {
    let rows = Rows {
        wrap: false,
        fills: true,
        outer: None,
        ..wrapping(Some(20.0), 10.0)
    };
    let arrangement = arrange(&[block(70.0)], rows);
    assert_eq!(
        pieces(&arrangement),
        [
            (0, 0, 0.0, 20.0),
            (0, 1, 0.0, 20.0),
            (0, 2, 0.0, 20.0),
            (0, 3, 0.0, 10.0),
        ]
    );
    assert_eq!(arrangement.rows.len(), 1);
    assert_eq!(arrangement.rows[0].columns, 4);
    assert_eq!(arrangement.end, 20.0);
}

#[test]
fn columns_of_no_height_still_take_a_pixel_each() {
    let arrangement = arrange(&[block(4.0)], wrapping(Some(0.0), 5.0));
    let starts: Vec<f32> = arrangement
        .placed
        .iter()
        .map(|placed| placed.start)
        .collect();
    assert_eq!(starts, [0.0, 0.0, 5.0, 5.0]);
    assert!(
        arrangement
            .placed
            .iter()
            .all(|placed| placed.piece.size == 1.0)
    );
}

#[test]
fn without_a_height_forced_breaks_fill_the_rows() {
    let mut items = vec![block(10.0), block(30.0), block(20.0)];
    items[0].break_after = true;
    items[1].break_after = true;
    let arrangement = arrange(&items, wrapping(None, 10.0));
    assert_eq!(
        pieces(&arrangement),
        [
            (0, 0, 0.0, 10.0),
            (1, 1, 0.0, 30.0),
            // The last row balances.
            (2, 0, 40.0, 10.0),
            (2, 1, 40.0, 10.0),
        ]
    );
    assert_eq!(arrangement.end, 50.0);
}

#[test]
fn without_a_height_the_last_row_fills_with_column_fill_auto() {
    let rows = Rows {
        fills: true,
        outer: None,
        ..wrapping(None, 10.0)
    };
    let arrangement = arrange(&[block(30.0)], rows);
    assert_eq!(pieces(&arrangement), [(0, 0, 0.0, 30.0)]);
    assert_eq!(arrangement.end, 30.0);
}

#[test]
fn a_box_with_size_containment_moves_whole_to_the_next_column() {
    let mut contained = block(15.0);
    contained.monolithic = true;
    let rows = Rows {
        fills: true,
        outer: None,
        ..wrapping(Some(20.0), 10.0)
    };
    let arrangement = arrange(&[block(10.0), contained], rows);
    assert_eq!(pieces(&arrangement), [(0, 0, 0.0, 10.0), (1, 1, 0.0, 15.0)]);
}

#[test]
fn the_least_length_tries_the_even_share_first() {
    assert_eq!(least_length(&|length| length >= 7.0, 8.0, 20.0), 8.0);
    assert_eq!(least_length(&|length| length >= 30.0, 8.0, 20.0), 20.0);
    let found = least_length(&|length| length >= 12.0, 8.0, 20.0);
    assert!((12.0..12.1).contains(&found), "{found}");
}

#[test]
fn an_offset_in_the_gap_after_a_row_belongs_to_the_next_row() {
    let rows = wrapping(Some(20.0), 10.0);
    assert_eq!(row_around(5.0, 20.0, rows), (0.0, 20.0));
    assert_eq!(row_around(20.0, 20.0, rows), (0.0, 20.0));
    assert_eq!(row_around(25.0, 20.0, rows), (30.0, 50.0));
    assert_eq!(start_of_row(5.0, 0.0, wrapping(Some(0.0), 0.0)), 5.0);
    let unwrapped = Rows {
        wrap: false,
        ..rows
    };
    assert_eq!(start_of_row(45.0, 20.0, unwrapped), 0.0);
}

#[test]
fn rows_are_active_with_a_height_or_wrapping() {
    assert!(!ColumnRows::default().is_active());
}

#[test]
fn without_a_height_a_spanner_sits_below_the_row_before_it() {
    let arrangement = arrange(
        &[block(10.0), block(10.0), spanner(5.0), block(20.0)],
        wrapping(None, 10.0),
    );
    assert_eq!(
        pieces(&arrangement),
        [
            (0, 0, 0.0, 10.0),
            (1, 1, 0.0, 10.0),
            (2, 0, 10.0, 5.0),
            (3, 0, 15.0, 10.0),
            (3, 1, 15.0, 10.0),
        ]
    );
}

#[test]
fn balancing_keeps_a_box_that_avoids_breaks_whole_where_it_fits() {
    let mut avoiding = block(15.0);
    avoiding.avoid_inside = true;
    let arrangement = arrange(&[avoiding], wrapping(Some(20.0), 10.0));
    assert_eq!(pieces(&arrangement), [(0, 0, 0.0, 15.0)]);
    assert_eq!(arrangement.rows[0].length, 15.0);
}

#[test]
fn balancing_keeps_a_row_as_long_as_its_lines() {
    let mut paragraph = block(10.0);
    paragraph.lines = Some(vec![(0.0, 10.0)]);
    let arrangement = arrange(&[paragraph, spanner(5.0)], wrapping(Some(20.0), 10.0));
    assert_eq!(arrangement.rows[0].length, 10.0);
    assert_eq!(arrangement.placed[1].start, 10.0);
}
