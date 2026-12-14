use super::*;

/// A child `block` long along the block axis, with the line extents `lines`.
fn item(block: f32, lines: Option<Vec<(f32, f32)>>) -> Item {
    Item {
        child: 0,
        size: Size {
            width: block,
            height: 100.0,
        },
        block,
        margin: Edges::default(),
        block_margins: (0.0, 0.0),
        break_before: false,
        break_after: false,
        avoid_inside: false,
        monolithic: false,
        lines,
        end_edge: 0.0,
        orphans: 1,
        widows: 1,
        spanner: false,
        float: None,
        wrapper: None,
        nested: None,
    }
}

/// `count` lines 10 long each.
fn lines(count: usize) -> Option<Vec<(f32, f32)>> {
    Some(
        (0..count)
            .map(|line| (line as f32 * 10.0, line as f32 * 10.0 + 10.0))
            .collect(),
    )
}

/// The item, the column and the line range of a piece.
type Placement = (usize, usize, Option<(usize, usize)>);

/// The placement of each piece.
fn columns(pieces: &[Piece]) -> Vec<Placement> {
    pieces
        .iter()
        .map(|piece| (piece.item, piece.column, piece.lines))
        .collect()
}

#[test]
fn a_forced_break_after_a_child_starts_the_next_column() {
    let mut first = item(30.0, None);
    first.break_after = true;
    let (pieces, end) = place(&[first, item(20.0, None)], 100.0);
    assert_eq!(columns(&pieces), [(0, 0, None), (1, 1, None)]);
    assert_eq!(end, 20.0);
}

#[test]
fn too_few_lines_for_orphans_move_the_paragraph_to_the_next_column() {
    let mut paragraph = item(30.0, lines(3));
    paragraph.orphans = 2;
    let (pieces, _) = place(&[item(85.0, None), paragraph], 100.0);
    assert_eq!(columns(&pieces), [(0, 0, None), (1, 1, Some((0, 3)))]);
}

#[test]
fn widows_that_no_column_holds_give_way() {
    let mut paragraph = item(50.0, lines(5));
    paragraph.widows = 3;
    let (pieces, _) = place(&[paragraph], 25.0);
    assert_eq!(
        columns(&pieces),
        [
            (0, 0, Some((0, 2))),
            (0, 1, Some((2, 4))),
            (0, 2, Some((4, 5)))
        ]
    );
}

#[test]
fn a_paragraph_without_lines_is_sliced_as_a_box() {
    let (pieces, end) = place(&[item(150.0, Some(Vec::new()))], 100.0);
    assert_eq!(columns(&pieces), [(0, 0, None), (0, 1, None)]);
    assert_eq!(end, 50.0);
}

#[test]
fn only_finite_line_extents_break_between_columns() {
    assert!(finite(&[(0.0, 10.0)]));
    assert!(!finite(&[(0.0, f32::NAN)]));
    assert!(!finite(&[(f32::INFINITY, 10.0)]));
}

#[test]
fn a_box_longer_than_the_columns_allow_overflows_the_last() {
    let (pieces, _) = place(&[item(1.0e9, None)], 1.0);
    assert_eq!(pieces.len(), MAX_COLUMNS);
    assert_eq!(
        pieces.last().map(|piece| piece.column),
        Some(MAX_COLUMNS - 1)
    );
}
