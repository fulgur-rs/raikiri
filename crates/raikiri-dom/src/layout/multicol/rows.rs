//! Rows of columns: `column-height` and `column-wrap` (CSS Multi-column
//! Layout 2 §3).
//!
//! `column-height` gives the columns of a horizontal multicol container a
//! block size of their own, whatever the height of the container. With
//! `column-wrap: wrap` (or `auto`, which wraps when there is a column height)
//! the columns that do not fit in one row of `column-count` columns go on in
//! a new row below it, `row-gap` further down; without a column height the
//! rows of a wrapping container take the height of its content box, or, when
//! that is not definite, end only where forced breaks fill a row.
//!
//! As in Chromium, the rows stand at fixed offsets: row `k` of columns
//! `column-height` long starts `k` times that length plus the row gap from
//! the top of the content box, like the pages of a fragmentation context.
//! What a spanner (`column-span: all`) takes comes out of the room of the row
//! it is in: a spanner that does not fit what is left of a row that holds
//! content goes whole to the start of the next one, and the content after a
//! spanner goes on in the room the spanner leaves in its row, or in the next
//! row. The content before a spanner, and the content of the last row unless
//! `column-fill: auto`, balance their columns. A container that does not
//! wrap keeps one row and adds columns past its inline end.
//!
//! The stream of children is the one the vertical strategy breaks (see
//! [`super::stream`]); a box that only holds blocks puts them in its place,
//! spanners included. Containers with other content keep the ordinary
//! multicol layout.

use super::stream::*;
use super::*;
use crate::fragment::{ColumnRows, FragmentRect, LayoutFragment};
use crate::node::MulticolTextFragment;
use raikiri_style::property::{BreakBetween, BreakInside};

#[cfg(test)]
mod tests;

/// The least length a column takes from the stream, as in Chromium: a
/// column of no height still holds a pixel of its content.
const MIN_PROGRESS: f32 = 1.0;

/// A piece of an item, where the rows put it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placed {
    /// The piece, with its column within its row in `piece.column`.
    piece: Piece,
    /// Where the piece's column starts, along the block axis from the top
    /// of the content box.
    start: f32,
    /// The row the piece is in, among those of [`Arrangement::rows`].
    row: usize,
}

/// A row of columns, or a spanner.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RowBox {
    /// Where the row starts, from the top of the content box.
    start: f32,
    /// The block size of its columns, or of the spanner with its margins.
    length: f32,
    /// The number of its first column among those of the container, which
    /// names the fragmentainer of each of its columns.
    first_column: usize,
    /// The columns it holds.
    columns: usize,
}

/// Where the rows put the stream of a container.
#[derive(Debug, Default, PartialEq)]
struct Arrangement {
    placed: Vec<Placed>,
    rows: Vec<RowBox>,
    /// Where the content of the container ends, from the top of its content
    /// box.
    end: f32,
}

/// How the rows of a container break the stream.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rows {
    /// The number of columns in a row.
    count: usize,
    /// The block size of the columns, `None` when nothing bounds it.
    height: Option<f32>,
    /// Whether a full row goes on in a new row below it.
    wrap: bool,
    /// The gap between two rows.
    gap: f32,
    /// Whether the last row fills its columns in turn (`column-fill: auto`)
    /// rather than balance them.
    fills: bool,
    /// The ends of the fragmentainers of an outer fragmentation context that
    /// the container is broken across, which move and cut its rows.
    outer: Option<OuterBreaks>,
}

/// Where the fragmentainers of an outer fragmentation context end, along the
/// block axis from the top of the content box of a container broken across
/// them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct OuterBreaks {
    /// The room the first fragmentainer leaves the content box.
    first: f32,
    /// The block size of each later fragmentainer.
    later: f32,
}

impl OuterBreaks {
    /// Where the fragmentainer `index` ends.
    fn end(self, index: usize) -> f32 {
        self.first + index as f32 * self.later
    }

    /// Where the fragmentainer `index` starts.
    fn start(self, index: usize) -> f32 {
        index
            .checked_sub(1)
            .map_or(0.0, |previous| self.end(previous))
    }

    /// The fragmentainer that holds what starts at `offset`: one that ends
    /// there holds nothing that starts at its end.
    fn index_of(self, offset: f32) -> usize {
        if offset < self.first - EPSILON {
            return 0;
        }
        (((offset - self.first + EPSILON) / self.later)
            .floor()
            .max(0.0) as usize
            + 1)
        .min(MAX_COLUMNS)
    }

    /// The fragmentainer whose end `offset` reaches: the last one that what
    /// ends at `offset` takes room in.
    fn index_reaching(self, offset: f32) -> usize {
        if offset <= self.first + EPSILON {
            return 0;
        }
        (((offset - self.first - EPSILON) / self.later)
            .ceil()
            .max(0.0) as usize)
            .min(MAX_COLUMNS)
    }
}

impl Arrangement {
    /// Record the `pieces` of the run of items that starts at `first`, whose
    /// columns are numbered across rows of `count`, from the row `rows`
    /// gives each by that number.
    fn record(
        &mut self,
        first: usize,
        pieces: &[Piece],
        count: usize,
        rows: &dyn Fn(usize) -> (f32, f32),
    ) {
        let taken = columns_taken(pieces);
        let base = self.rows.len();
        let mut column = self
            .rows
            .last()
            .map_or(0, |row| row.first_column + row.columns);
        for row in 0..taken.div_ceil(count) {
            let (start, length) = rows(row);
            let columns = (taken - row * count).min(count);
            self.rows.push(RowBox {
                start,
                length,
                first_column: column,
                columns,
            });
            column += columns;
        }
        self.placed.extend(pieces.iter().map(|&piece| Placed {
            piece: Piece {
                item: piece.item + first,
                column: piece.column % count,
                ..piece
            },
            start: self.rows[base + piece.column / count].start,
            row: base + piece.column / count,
        }));
    }
}

/// Place the spanner `index` of `items`, a paragraph whose border box starts
/// `before` below `cursor`, where the outer fragmentainers `breaks` end
/// before it does: its lines go on in the next ones, broken as the lines of
/// a column are, and a paragraph that content precedes and that no break
/// between lines may leave in what is left of the fragmentainer moves to the
/// next one whole, as in Chromium. Where the next content starts, or `None`
/// for a spanner without lines or one that ends in the fragmentainer it
/// starts in.
fn place_paragraph_spanner(
    out: &mut Arrangement,
    items: &[Item],
    index: usize,
    (cursor, before): (f32, f32),
    breaks: OuterBreaks,
) -> Option<f32> {
    let item = &items[index];
    let extents = item.lines.as_deref().filter(|lines| !lines.is_empty())?;
    let (_, after) = item.block_margins;
    let fragmentainer = breaks.index_of(cursor);
    let boundary = breaks.end(fragmentainer);
    (cursor + before + item.block_size() > boundary + EPSILON).then_some(())?;
    let room = boundary - cursor - before;
    let count = extents.len();
    let fitting = extents
        .iter()
        .take_while(|line| line.1 <= room + EPSILON)
        .count();
    let follows_content = cursor > breaks.start(fragmentainer) + EPSILON;
    let kept = fitting.min(count - item.widows.clamp(1, count));
    let mut spanner = item.clone();
    spanner.spanner = false;
    let mut first = (cursor, fragmentainer);
    // A paragraph that avoids a break inside it also starts the next outer
    // column, as a box does in the stream.
    if follows_content && (item.avoid_inside || kept < item.orphans.min(count)) {
        // A margin that an unforced break precedes is truncated.
        spanner.block_margins.0 = 0.0;
        first = (boundary, fragmentainer + 1);
    } else {
        spanner.block_margins.0 = before;
    }
    let height = |column: usize| match column {
        0 => breaks.end(first.1) - first.0,
        _ => breaks.later,
    };
    let (pieces, end) = super::stream::place_in(std::slice::from_ref(&spanner), &height);
    let columns = pieces.last().map_or(0, |piece| piece.column);
    let start_of = |column: usize| match column {
        0 => first.0,
        column => breaks.start(first.1 + column),
    };
    for column in 0..=columns {
        let start = start_of(column);
        out.rows.push(RowBox {
            start,
            length: if column == columns {
                end - after.max(0.0)
            } else {
                height(column)
            },
            first_column: out
                .rows
                .last()
                .map_or(0, |row| row.first_column + row.columns),
            columns: 1,
        });
        let row = out.rows.len() - 1;
        out.placed.extend(
            pieces
                .iter()
                .filter(|piece| piece.column == column)
                .map(|piece| Placed {
                    piece: Piece {
                        item: index,
                        column: 0,
                        ..*piece
                    },
                    start,
                    row,
                }),
        );
    }
    Some(start_of(columns) + end - after.max(0.0) + after)
}

impl Rows {
    /// The row of columns `height` long that holds `offset`, or the next one
    /// when `offset` lies in the gap after a row, from its start to its end.
    fn row_around(self, offset: f32, height: f32) -> (f32, f32) {
        let Some(breaks) = self.outer.filter(|_| self.wrap) else {
            return row_around(offset, height, self);
        };
        // Each row starts at least `height` after the one before it, which
        // is no less than a pixel here (see `breaks_in_outer_columns`).
        let mut start = 0.0f32;
        while offset > start + height + EPSILON {
            start = self.next_row(start, height, breaks);
        }
        (start, start + height)
    }

    /// Where the row after the one that starts at `start` starts: a row gap
    /// below it, at the start of the next outer fragmentainer when the gap
    /// reaches that, and there too when the row does not fit in what is left
    /// of the fragmentainer it would start in, as in Chromium.
    fn next_row(self, start: f32, height: f32, breaks: OuterBreaks) -> f32 {
        let end = start + height;
        let next = end + self.gap;
        let boundary = breaks.end(breaks.index_reaching(end));
        // Past the last outer fragmentainer counted, rows only follow one
        // another, so that each starts after the one before it.
        if boundary >= end - EPSILON
            && (boundary <= next + EPSILON || next + height > boundary + EPSILON)
        {
            boundary
        } else {
            next
        }
    }

    /// The row after the one that starts at `start`, with the columns
    /// `height` long that `self` gives.
    fn following(self, start: f32, height: f32) -> f32 {
        match self.outer.filter(|_| self.wrap) {
            Some(breaks) => self.next_row(start, height, breaks),
            None => start + height + self.gap,
        }
    }

    /// The pieces of the rows of columns `height` long from `cursor` on, in
    /// the row `row` (its start and its end): the rest of that row, then
    /// each row after it, each cut where an outer fragmentainer ends. Each
    /// piece holds a row of columns, from its start, as long as it is.
    fn pieces_from(self, cursor: f32, row: (f32, f32), height: f32) -> RowPieces {
        RowPieces {
            rows: self,
            height,
            pieces: Vec::new(),
            next: (cursor, row.0, row.1),
        }
    }
}

/// The pieces of rows that [`Rows::pieces_from`] gives, found as they are
/// asked for.
struct RowPieces {
    rows: Rows,
    height: f32,
    /// The start and the length of each piece found so far.
    pieces: Vec<(f32, f32)>,
    /// Where the next piece starts, with the start and the end of its row.
    next: (f32, f32, f32),
}

impl RowPieces {
    /// The start and the length of the piece `index`.
    fn get(&mut self, index: usize) -> (f32, f32) {
        let index = index.min(MAX_COLUMNS);
        while self.pieces.len() <= index {
            let (from, row_start, row_end) = self.next;
            let cut = self
                .rows
                .outer
                .filter(|_| self.rows.wrap)
                .map_or(f32::INFINITY, |breaks| breaks.end(breaks.index_of(from)));
            let end = row_end.min(cut);
            self.pieces.push((from, (end - from).max(0.0)));
            self.next = if end < row_end - EPSILON {
                (end, row_start, row_end)
            } else {
                let start = self.rows.following(row_start, self.height);
                (start, start, start + self.height)
            };
        }
        self.pieces[index]
    }
}

/// The least length up to `limit` at which `fits` holds, trying `guess`
/// first: the even share of the content, which holds when breaks allow it.
fn least_length(fits: &dyn Fn(f32) -> bool, guess: f32, limit: f32) -> f32 {
    if !fits(limit) {
        return limit;
    }
    let guess = guess.clamp(0.0, limit);
    if fits(guess) {
        return guess;
    }
    let (mut low, mut high) = (guess, limit);
    for _ in 0..BALANCE_STEPS {
        if high - low <= 1.0 / 64.0 {
            break;
        }
        let middle = (low + high) / 2.0;
        if fits(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

/// Place the monolithic spanner `item`, the item `index`, whose block-start
/// margin is `before`, at `cursor` among outer columns that `breaks` ends.
/// Nothing breaks it: one that follows content and that the rest of the
/// outer column does not hold starts the next one, losing its margin there,
/// and one longer than a whole outer column overflows it, the content after
/// it starting the next one, as in Chromium. Returns the next cursor and the
/// margin that the next spanner collapses with.
fn place_monolithic_spanner(
    out: &mut Arrangement,
    item: &Item,
    index: usize,
    (cursor, before): (f32, f32),
    breaks: OuterBreaks,
) -> (f32, Option<f32>) {
    let (_, after) = item.block_margins;
    let fragmentainer = breaks.index_of(cursor);
    let boundary = breaks.end(fragmentainer);
    let moves = cursor > breaks.start(fragmentainer) + EPSILON
        && cursor + before + item.block_size() > boundary + EPSILON;
    let (from, top) = if moves {
        (boundary, boundary)
    } else {
        (cursor, cursor + before)
    };
    let end = top + item.block_size() + after;
    out.rows.push(RowBox {
        start: from,
        length: end - from,
        first_column: out
            .rows
            .last()
            .map_or(0, |row| row.first_column + row.columns),
        columns: 1,
    });
    out.placed.push(Placed {
        piece: Piece {
            item: index,
            column: 0,
            top: top - from,
            size: item.block_size(),
            origin: top - from,
            lines: None,
            row: 0,
        },
        start: from,
        row: out.rows.len() - 1,
    });
    let column_end = breaks.end(breaks.index_of(from));
    if end > column_end + EPSILON {
        (column_end, None)
    } else {
        (end, Some(after))
    }
}

/// Where the rows `rows` put `items`.
fn arrange(items: &[Item], rows: Rows) -> Arrangement {
    let mut out = Arrangement::default();
    let mut cursor = 0.0f32;
    let mut index = 0usize;
    // The block-end margin of the spanner just placed.
    let mut spanner_end_margin = None;
    // The block-end edge of the row the content last went in.
    let mut row_end = 0.0f32;
    while index < items.len() {
        let item = &items[index];
        if item.spanner {
            let (mut before, after) = item.block_margins;
            // The margins of adjoining spanners collapse.
            if let Some(previous) = spanner_end_margin {
                cursor -= previous;
                before = collapse(previous, before);
            }
            let size = before + item.block_size() + after;
            if let Some(height) = rows.height {
                let (start, end) = rows.row_around(cursor, height);
                // A spanner that an earlier one left in the gap after a row
                // starts the next row, and so does one that the rest of a
                // row holding content does not hold.
                if cursor < start {
                    cursor = start;
                } else if cursor > start + EPSILON && cursor + size > end + EPSILON && rows.wrap {
                    cursor = rows.following(start, height);
                }
                row_end = row_end.max(rows.row_around(cursor, height).1);
            }
            // An outer column end cuts a spanner that reaches past it: the
            // rest of it goes on at the top of the next outer column, as in
            // Chromium. Only those ends cut it: its negative margins move it
            // without shortening it. A paragraph breaks between its lines.
            let breaks = rows.outer.filter(|_| rows.wrap);
            if let Some(breaks) = breaks
                && let Some(next) =
                    place_paragraph_spanner(&mut out, items, index, (cursor, before), breaks)
            {
                cursor = next;
                spanner_end_margin = Some(after);
                index += 1;
                continue;
            }
            if let Some(breaks) = breaks
                && item.monolithic
            {
                (cursor, spanner_end_margin) =
                    place_monolithic_spanner(&mut out, item, index, (cursor, before), breaks);
                index += 1;
                continue;
            }
            // One that avoids a break inside it and that follows content
            // starts the next outer column when the rest of this one does not
            // hold it, losing its margin there; only a longer one is cut.
            let mut size = size;
            if let Some(breaks) = breaks
                && item.avoid_inside
            {
                let fragmentainer = breaks.index_of(cursor);
                let boundary = breaks.end(fragmentainer);
                if cursor > breaks.start(fragmentainer) + EPSILON
                    && cursor + before + item.block_size() > boundary + EPSILON
                {
                    cursor = boundary;
                    before = 0.0;
                    size = item.block_size() + after;
                }
            }
            let end = cursor + size;
            let (top, bottom) = (cursor + before, cursor + before + item.block_size());
            let mut from = cursor;
            for _ in 0..MAX_COLUMNS {
                let to = breaks.map_or(end, |breaks| breaks.end(breaks.index_of(from)).min(end));
                out.rows.push(RowBox {
                    start: from,
                    length: to - from,
                    first_column: out
                        .rows
                        .last()
                        .map_or(0, |row| row.first_column + row.columns),
                    columns: 1,
                });
                let last = to >= end - EPSILON;
                let shown = if from == cursor { top } else { top.max(from) };
                let shown_end = if last { bottom } else { bottom.min(to) };
                out.placed.push(Placed {
                    piece: Piece {
                        item: index,
                        column: 0,
                        top: shown - from,
                        size: (shown_end - shown).max(0.0),
                        origin: top - from,
                        lines: None,
                        row: 0,
                    },
                    start: from,
                    row: out.rows.len() - 1,
                });
                if last {
                    break;
                }
                from = to;
            }
            cursor += size;
            spanner_end_margin = Some(after);
            index += 1;
            continue;
        }
        spanner_end_margin = None;
        let end = index
            + items[index..]
                .iter()
                .position(|item| item.spanner)
                .unwrap_or(items.len() - index);
        let segment = &items[index..end];
        // The content before a spanner balances its columns, and so does the
        // last row unless the columns fill in turn.
        let balances = end < items.len() || !rows.fills;
        match rows.height {
            Some(height) => {
                let (start, mut end_of_row) = rows.row_around(cursor, height);
                let mut row_start = start;
                // Content that a spanner left in the gap after a row starts
                // the next row, and so does content that finds no room left
                // in its row.
                if cursor < start {
                    cursor = start;
                } else if rows.wrap && cursor > start + EPSILON && cursor >= end_of_row - EPSILON {
                    cursor = rows.following(start, height);
                    row_start = cursor;
                    end_of_row = cursor + height;
                }
                let count = rows.count;
                // The pieces of rows the columns of the segment fill, `count`
                // columns to a piece, or all of them in the one row of a
                // container that does not wrap.
                let slots = std::cell::RefCell::new(rows.pieces_from(
                    cursor,
                    (row_start, end_of_row),
                    height,
                ));
                let slot_of = |column: usize| if rows.wrap { column / count } else { 0 };
                let length = |column: usize| slots.borrow_mut().get(slot_of(column)).1;
                let breaking = |column: usize| length(column).max(MIN_PROGRESS);
                let (greedy, _) = place_in(segment, &breaking);
                let taken = columns_taken(&greedy);
                // The row the segment ends in, and the columns it may take.
                let (last, room) = if rows.wrap {
                    ((taken - 1) / count, ((taken - 1) / count + 1) * count)
                } else {
                    (0, count)
                };
                let mut last_length = length(last * count);
                let pieces = if balances && taken <= room {
                    let prefix = last * count;
                    let shared: f32 = greedy
                        .iter()
                        .filter(|piece| piece.column >= prefix)
                        .map(|piece| piece.size)
                        .sum();
                    let lengths = |balanced: f32| {
                        move |column: usize| {
                            if rows.wrap && column < prefix {
                                breaking(column)
                            } else {
                                balanced.max(MIN_PROGRESS)
                            }
                        }
                    };
                    let fits = |balanced: f32| {
                        columns_taken(&place_in(segment, &lengths(balanced)).0) <= room
                    };
                    // The last row is no shorter than its lines, the orphans
                    // and widows of its paragraphs, and a box that avoids
                    // breaks inside it or that nothing breaks, where a row
                    // holds that.
                    let first_in_row = greedy
                        .iter()
                        .find(|piece| piece.column >= prefix)
                        .map_or(segment.len(), |piece| piece.item);
                    // The segment's first item keeps its block-start
                    // margin, as does one after a forced break; an unforced
                    // column break truncates any other.
                    let in_row = &segment[first_in_row..];
                    let keeps_margin = first_in_row == 0
                        || segment[first_in_row].break_before
                        || segment[first_in_row - 1].break_after;
                    let whole = least_column_length(in_row, keeps_margin);
                    let guess = (shared / count as f32).max(whole);
                    last_length = least_length(&fits, guess, last_length);
                    place_in(segment, &lengths(last_length)).0
                } else {
                    greedy
                };
                let row_count = if rows.wrap {
                    columns_taken(&pieces).div_ceil(count)
                } else {
                    1
                };
                let unwrapped = (!rows.wrap).then(|| columns_taken(&pieces).max(1));
                out.record(index, &pieces, unwrapped.unwrap_or(count), &|row| {
                    let (start, length) = slots.borrow_mut().get(row);
                    (
                        start,
                        if row + 1 == row_count {
                            last_length
                        } else {
                            length
                        },
                    )
                });
                // The content ends in the last piece it fills, which ends
                // the row where it is the last piece of it.
                let (last_start, last_room) = slots.borrow_mut().get(row_count - 1);
                row_end = row_end.max(last_start + last_room);
                cursor = last_start + last_length;
            }
            None => {
                // Nothing bounds the columns: forced breaks fill the rows,
                // `count` runs of content to a row.
                let mut from = 0usize;
                for group in forced_runs(segment, rows.count) {
                    let group_items = &segment[from..group];
                    let ends = unbroken_column_ends(group_items);
                    // A row that its forced breaks fill takes its longest
                    // run, as does the last row when it does not balance.
                    let length = if !balances || ends.len() >= rows.count {
                        ends.into_iter().fold(0.0, f32::max)
                    } else {
                        balanced_height(group_items, rows.count, None)
                    };
                    if from > 0 {
                        cursor += rows.gap;
                    }
                    let (pieces, _) = place(group_items, length.max(MIN_PROGRESS));
                    let start = cursor;
                    out.record(index + from, &pieces, rows.count, &|_| (start, length));
                    cursor += length;
                    from = group;
                }
                row_end = cursor;
            }
        }
        index = end;
    }
    // A container that does not wrap is as tall as its columns, whatever
    // overflows them after a spanner, as in Chromium.
    out.end = match rows.height {
        Some(height) if !rows.wrap => height,
        _ => cursor.max(row_end),
    };
    out
}

/// The start of the row of columns `height` long that holds `offset`, or of
/// the next one when `offset` lies in the gap after a row.
fn start_of_row(offset: f32, height: f32, rows: Rows) -> f32 {
    if !rows.wrap {
        return 0.0;
    }
    let pitch = height + rows.gap;
    if pitch <= EPSILON {
        return offset.max(0.0);
    }
    let row = ((offset + EPSILON) / pitch).floor().max(0.0);
    let start = row * pitch;
    // An offset in the gap after a row belongs to the next row.
    if offset > start + height + EPSILON {
        start + pitch
    } else {
        start
    }
}

/// The start and the end of the row [`start_of_row`] finds for `offset`.
fn row_around(offset: f32, height: f32, rows: Rows) -> (f32, f32) {
    let start = start_of_row(offset, height, rows);
    (start, start + height)
}

/// The ends of the runs of `items` that rows of `count` columns hold when
/// only forced breaks end the columns: one end after each `count` runs, and
/// the end of the items.
fn forced_runs(items: &[Item], count: usize) -> Vec<usize> {
    let mut ends = Vec::new();
    let mut runs = 1usize;
    for index in 1..items.len() {
        if items[index].break_before || items[index - 1].break_after {
            if runs == count {
                ends.push(index);
                runs = 1;
            } else {
                runs += 1;
            }
        }
    }
    ends.push(items.len());
    ends
}

/// Whether `index` is a horizontal multicol container whose rows of columns
/// this strategy lays out, with the children it places.
pub(super) fn supported(tree: &LayoutSession<'_>, index: usize) -> Option<Vec<usize>> {
    let style = tree.nodes.multicol_style(index)?;
    if !style.rows.is_active()
        || !style.horizontal
        || tree.nodes[index].used_writing_mode.is_vertical()
        || !tree.context.fragmentation_stack.is_empty() && !breaks_in_outer_columns(tree, index, style)
        || multicol_has_out_of_flow_descendant(tree, index)
        || multicol_has_nested_descendant(tree, index)
            && (!tree.context.fragmentation_stack.is_empty()
                || !holds_columns_only_as_children(tree, index))
        // The container's own lines would need a paragraph of their own.
        || layout_node(tree, index).ifc.is_some()
        || style_of(tree, index).aspect_ratio().is_some()
    {
        return None;
    }
    let mut placed = Vec::new();
    let mut floated = false;
    let accepts = Accepts {
        spanners_in_wrappers: true,
        block_axis_is_y: true,
    };
    for child in flow_children(tree, index) {
        if tree.nodes[child].is_multicol_container() {
            placed.push(child);
            continue;
        }
        place_child(
            tree,
            index,
            child,
            (true, accepts),
            (&mut placed, &mut floated),
        )?;
    }
    // A float stands beside the content of its column, which this strategy
    // does not place.
    (!floated && !placed.is_empty()).then_some(placed)
}

/// Whether every column container inside the container `index` is one of
/// its children that the rows break (see [`nested_children`]).
fn holds_columns_only_as_children(tree: &LayoutSession<'_>, index: usize) -> bool {
    flow_children(tree, index).into_iter().all(|child| {
        if tree.nodes[child].is_multicol_container() {
            nested_children(tree, index, child).is_some()
        } else {
            !multicol_has_nested_descendant(tree, child)
        }
    })
}

/// Whether the rows of the container `index`, in the columns of another,
/// go on in those columns as [`plan_nested`] breaks them: rows of a column
/// height of their own that wrap, in a container whose height follows them,
/// in outer columns of a set height that no other column container holds,
/// with no minimum block size, generated content or break avoidance of its
/// own.
/// Other containers there keep the ordinary layout, which fills columns as
/// tall as the outer ones, as Chromium does when the rows do not wrap or
/// have no height.
fn breaks_in_outer_columns(tree: &LayoutSession<'_>, index: usize, style: MulticolStyle) -> bool {
    let css = style_of(tree, index);
    let node = layout_node(tree, index);
    let stack = &tree.context.fragmentation_stack;
    stack.len() == 1
        && stack[0].available_height.is_some()
        // Only the outer container's own children go on in its columns.
        && tree
            .taffy_parent_of(index)
            .is_some_and(|parent| tree.nodes[parent].is_multicol_container())
        && style.rows.wrap
        && style.rows.height.is_some_and(|height| height >= MIN_PROGRESS)
        && !style.height_definite
        && css.size().height.is_auto()
        && css.min_size().height.is_auto()
        && css.max_size().height.is_auto()
        && !node.clones_box_decorations
        && !node.has_logical_min_block_size
        && !node.has_before_or_after_content
        && node.break_inside == BreakInside::Auto
}

/// The used rows of the container: its column height, or, for a container
/// that wraps without one, the height of its content box when that is
/// definite.
fn used_rows(rows: ColumnRows, content_height: Option<f32>, count: usize, fills: bool) -> Rows {
    let gap = (rows.gap
        + rows.gap_percent.map_or(0.0, |percent| {
            content_height.unwrap_or(0.0) * percent / 100.0
        }))
    .max(0.0);
    Rows {
        count,
        height: rows.height.or(content_height),
        wrap: rows.wrap,
        gap,
        fills,
        outer: None,
    }
}

/// Lay out the multicol container `node_id`, whose rows of columns
/// [`supported`] takes, with its `children`; `None` where its content turns
/// out to be beyond this strategy, which leaves the container to the other
/// ones.
pub(super) fn layout(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    style: MulticolStyle,
    children: &[usize],
) -> Option<LayoutOutput> {
    let index = usize::from(node_id);
    let perform = inputs.run_mode == RunMode::PerformLayout;
    // A measure lays the paragraphs out again, which forgets where the last
    // layout placed their lines in the columns; the measure puts that back.
    let placements: Vec<LinePlacement> = if perform {
        Vec::new()
    } else {
        line_placements(tree, children)
    };
    // The block layout of the container sizes its border box and finds the
    // static positions of its own out-of-flow boxes, which leave the columns.
    let (mut output, oof_deferred) =
        crate::layout::dispatch::block_layout_deferring_local_oof(tree, node_id, inputs, None);
    let css = style_of(tree, index);
    let parent_width = inputs.parent_size.width;
    let basis = parent_width.unwrap_or(output.size.width).max(0.0);
    let insets = container_insets(tree, index, basis);
    let content_width = (output.size.width - insets.left - insets.right).max(0.0);
    let vertical_edges = insets.top + insets.bottom;
    // The height of the content box when it does not follow the content.
    let authored = if style.height_definite {
        multicol_definite_dimension(tree, css.size().height, inputs.parent_size.height).map(
            |height| {
                multicol_authored_content_height(
                    tree,
                    index,
                    height,
                    parent_width,
                    output.size.width,
                )
            },
        )
    } else {
        None
    };
    // A definite height that the parent allocates, as a flex container
    // does when it shrinks the box, wins over the authored one.
    let allocated = inputs
        .known_dimensions
        .height
        .filter(|_| inputs.known_dimensions_are_definite.height)
        .map(|height| (height - vertical_edges).max(0.0));
    // A maximum height bounds the rows in ways this strategy does not follow.
    let maximum = multicol_definite_dimension(
        tree,
        css.max_size().height.into(),
        inputs.parent_size.height,
    );
    if maximum.is_some() && allocated.or(authored).is_none() && style.rows.height.is_none() {
        restore(tree, placements);
        return None;
    }
    let content_box = |height: f32| {
        if css.box_sizing() == TaffyBoxSizing::BorderBox {
            (height - vertical_edges).max(0.0)
        } else {
            height
        }
    };
    let minimum = multicol_definite_dimension(
        tree,
        css.min_size().height.into(),
        inputs.parent_size.height,
    )
    .map_or(0.0, content_box);
    // The rows overflow a container that a maximum height holds shorter.
    let maximum = maximum.map_or(f32::INFINITY, content_box);
    // An authored height obeys the minimum and the maximum too.
    let content_height =
        allocated.or_else(|| authored.map(|height| height.min(maximum).max(minimum)));
    let Some(context) = FragmentationContext::resolve(content_width, None, style) else {
        restore(tree, placements);
        return None;
    };
    let column_width = context.column_width;
    let fills = style.column_fill == ColumnFillValue::Auto;
    let rows = used_rows(
        style.rows,
        content_height.filter(|_| style.rows.wrap),
        context.column_count,
        fills,
    );

    let mut items = Vec::with_capacity(children.len());
    for &child in children {
        let Some(item) = column_item(
            tree,
            index,
            child,
            (column_width, content_width),
            content_height,
        ) else {
            restore(tree, placements);
            return None;
        };
        items.push(item);
    }
    // Where a spanner goes in rows that nothing bounds is not known.
    if rows.height.is_none() && items.iter().any(|item| item.spanner) {
        restore(tree, placements);
        return None;
    }
    let arrangement = arrange(&items, rows);
    let content_block = content_height.unwrap_or_else(|| arrangement.end.min(maximum).max(minimum));
    let size = Size {
        width: output.size.width,
        height: inputs
            .known_dimensions
            .height
            .unwrap_or(content_block + vertical_edges),
    };
    output.size = size;
    if !perform {
        restore(tree, placements);
        return Some(output);
    }
    let reach = record(tree, index, (&items, &arrangement), context, insets, size)?;
    output.scrollable_overflow_rect = reach;
    output.overflow_origin = crate::layout::protocol::OverflowOrigin::Physical;
    if oof_deferred {
        crate::layout::dispatch::finish_block_local_oof(tree, node_id, &inputs, &mut output);
    }
    Some(output)
}

/// The rows of a column container that the columns of an outer container
/// break: where they go once a row that does not fit in what is left of an
/// outer column moves to the next one, and a row taller than an outer column
/// is cut at its end, as in Chromium.
pub(super) struct NestedRows {
    items: Vec<Item>,
    arrangement: Arrangement,
    context: FragmentationContext,
    insets: Edges<f32>,
    /// The inline size of the container's border box.
    width: f32,
    breaks: OuterBreaks,
    /// The block size of the container's box in each outer column it
    /// reaches.
    heights: Vec<f32>,
    /// The block size of the container's box in the first outer column.
    pub(super) first_height: f32,
    /// The outer columns it reaches after the first.
    pub(super) columns: usize,
    /// Where its border box ends in the last outer column it reaches, from
    /// the top of that column.
    pub(super) end: f32,
}

/// Plan how the rows of the column container `index`, whose border box its
/// own layout made `size` and which starts `offset` below the top of an
/// outer column `height` long, go on in the following outer columns.
/// Percentages of its padding resolve against `basis`. A bottom padding and
/// border that the outer column holding the last row has no room for move
/// on to the next one, as Chromium's do. `None` when this strategy does not
/// lay the rows out (see [`breaks_in_outer_columns`]).
pub(super) fn plan_nested(
    tree: &mut LayoutSession<'_>,
    index: usize,
    size: Size<f32>,
    offset: f32,
    height: f32,
    basis: f32,
) -> Option<NestedRows> {
    let style = tree.nodes.multicol_style(index)?;
    let children = supported(tree, index)?;
    let insets = container_insets(tree, index, basis);
    let width = size.width;
    let content_width = (width - insets.left - insets.right).max(0.0);
    let first = height - offset - insets.top;
    let context = FragmentationContext::resolve(content_width, None, style)?;
    let mut rows = used_rows(
        style.rows,
        None,
        context.column_count,
        style.column_fill == ColumnFillValue::Auto,
    );
    // A top padding and border that reach past the outer column, or outer
    // columns shorter than a pixel, leave the container's own layout.
    (first >= 0.0 && height >= MIN_PROGRESS).then_some(())?;
    let breaks = OuterBreaks {
        first,
        later: height,
    };
    rows.outer = Some(breaks);
    // The children are laid out again below; where that gives up, they get
    // back the placements of the container's own layout, which stays.
    let kept = keep_placements(tree, &children);
    let mut items = Vec::with_capacity(children.len());
    for &child in &children {
        let Some(item) = column_item(
            tree,
            index,
            child,
            (context.column_width, content_width),
            None,
        ) else {
            kept.put_back(tree);
            return None;
        };
        items.push(item);
    }
    let arrangement = arrange(&items, rows);
    let mut columns = breaks.index_reaching(arrangement.end);
    // A monolithic spanner longer than an outer column overflows it, and the
    // container's box there grows with it, as Chromium's does.
    let reach = |column: usize| {
        arrangement
            .rows
            .iter()
            .filter(|row| breaks.index_of(row.start) == column)
            .map(|row| row.start + row.length)
            .fold(breaks.start(column), f32::max)
    };
    let mut heights: Vec<f32> = (0..columns)
        .map(|column| breaks.end(column).max(reach(column)) - breaks.start(column))
        .collect();
    let last = arrangement.end.max(reach(columns)) - breaks.start(columns);
    heights.push(last);
    heights[0] += insets.top;
    let last = heights[columns];
    if arrangement.end + insets.bottom > breaks.end(columns) + EPSILON {
        heights[columns] = last;
        heights.push(insets.bottom);
        columns += 1;
    } else {
        heights[columns] = last + insets.bottom;
    }
    // The end counts from the top of its outer column, which in the first
    // one lies `offset` above the box.
    let end = heights[columns] + if columns == 0 { offset } else { 0.0 };
    Some(NestedRows {
        first_height: heights[0],
        end,
        heights,
        items,
        arrangement,
        context,
        insets,
        width,
        breaks,
        columns,
    })
}

/// What a layout of the rows left in the children of a container: where
/// each stands, and where the lines of a paragraph are in the columns.
struct KeptPlacements {
    layouts: Vec<(usize, BoxLayout)>,
    lines: Vec<LinePlacement>,
}

impl KeptPlacements {
    /// Put back what [`keep_placements`] kept.
    fn put_back(self, tree: &mut LayoutSession<'_>) {
        for (child, layout) in self.layouts {
            tree.nodes[child].layout = layout;
        }
        restore(tree, self.lines);
    }
}

/// Keep where the last layout of the rows placed `children`, to put back
/// after a layout of them that is not used.
fn keep_placements(tree: &LayoutSession<'_>, children: &[usize]) -> KeptPlacements {
    KeptPlacements {
        layouts: children
            .iter()
            .map(|&child| (child, tree.nodes[child].layout))
            .collect(),
        lines: line_placements(tree, children),
    }
}

/// Record the rows that `plan` breaks across outer columns, in place of the
/// records of the container's own layout of them: its box `root` in the
/// first outer column, and a box of its own in each later one, which stands
/// `row_step` further along the inline axis and starts `row_top` from the
/// top of the first box, at the top of its outer column.
pub(super) fn apply_nested(
    tree: &mut LayoutSession<'_>,
    root: usize,
    plan: &NestedRows,
    row_top: f32,
    row_step: f32,
) -> Option<()> {
    let first = tree.fragment_tree.fragments[root];
    tree.fragment_tree.fragments[root].rect.height = plan.first_height;
    let stale: Vec<usize> = tree
        .fragment_tree
        .fragments
        .iter()
        .enumerate()
        .filter(|(_, fragment)| fragment.parent == Some(root))
        .map(|(index, _)| index)
        .collect();
    tree.fragment_tree.retire_subtrees(stale);
    let mut records = vec![(root, Point::ZERO)];
    // Each box is a slice of the whole box, which its border and background
    // follow (CSS Fragmentation 3, 5.4): the group of its outer column names
    // the slice.
    let mut slices = Vec::with_capacity(plan.columns + 1);
    let mut slice_start = 0.0f32;
    for column in 0..=plan.columns {
        let height = plan.heights[column];
        slices.push(crate::fragment::MulticolGroup {
            context: FragmentationContext {
                origin_x: plan.insets.left,
                origin_y: if column == 0 { plan.insets.top } else { 0.0 },
                available_height: Some(height),
                column_index: first.fragmentainer + column,
                ..plan.context
            },
            height,
            occupied: std::collections::BTreeSet::new(),
            slice: Some((slice_start, slice_start + height)),
            run_start: None,
            min_height: 0.0,
        });
        slice_start += height;
    }
    tree.nodes.column_results_mut(first.node_id).multicol_rows = slices;
    for (column, &height) in plan.heights.iter().enumerate().skip(1) {
        let origin = Point {
            x: column as f32 * row_step,
            y: row_top,
        };
        let record = tree.fragment_tree.try_push(LayoutFragment {
            node_id: first.node_id,
            parent: first.parent,
            fragmentainer: first.fragmentainer + column,
            rect: FragmentRect {
                x: first.rect.x + origin.x,
                y: first.rect.y + origin.y,
                width: first.rect.width,
                height,
            },
            fragmentainer_clip: None,
            fragment_index: 0,
            fragment_count: 1,
            line_start: None,
            line_end: None,
        })?;
        records.push((record, origin));
    }
    let boxes = Boxes {
        records,
        breaks: Some(plan.breaks),
        top: plan.insets.top,
    };
    record_in(
        tree,
        first.node_id,
        (&plan.items, &plan.arrangement),
        plan.context,
        plan.insets,
        Size {
            width: plan.width,
            height: plan.first_height,
        },
        &boxes,
    )
    .map(drop)
}

/// Where the last layout placed the lines of a paragraph in the columns:
/// the paragraph and what its root records of that.
type LinePlacement = (
    usize,
    Option<Vec<MulticolTextFragment>>,
    bool,
    bool,
    Vec<Option<(f32, f32)>>,
    Option<Option<f32>>,
);

/// Where the last layout placed the lines of the paragraphs among
/// `children` in the columns.
fn line_placements(tree: &LayoutSession<'_>, children: &[usize]) -> Vec<LinePlacement> {
    children
        .iter()
        .filter_map(|&child| {
            let root = tree.nodes[child].ifc.as_ref()?;
            Some((
                child,
                root.multicol_fragments.clone(),
                root.multicol_fragment_origins_recorded,
                root.multicol_fragment_physical_offsets,
                root.multicol_piece_extents.clone(),
                root.columns_last_baseline,
            ))
        })
        .collect()
}

/// Put back the line placements of the paragraphs that a measure laid out
/// again (see [`layout`]).
fn restore(tree: &mut LayoutSession<'_>, placements: Vec<LinePlacement>) {
    for (child, fragments, recorded, physical, extents, baseline) in placements {
        if let Some(root) = tree.nodes[child].ifc.as_mut() {
            root.set_column_placement(fragments, extents);
            root.multicol_fragment_origins_recorded = recorded;
            root.multicol_fragment_physical_offsets = physical;
            root.columns_last_baseline = baseline;
        }
    }
}

/// The child `child` of the container `index` laid out in a column
/// `column_width` wide, or across the content box `content_width` wide for
/// a spanner, as an item of the stream. `content_height` is the height of
/// the content box when it is definite, which percentages of a block size
/// resolve against.
fn column_item(
    tree: &mut LayoutSession<'_>,
    index: usize,
    child: usize,
    (column_width, content_width): (f32, f32),
    content_height: Option<f32>,
) -> Option<Item> {
    let spanner = spanning::is_spanner(tree, child);
    let room = if spanner { content_width } else { column_width };
    let child_style = style_of(tree, child);
    let margin = child_style.margin();
    let (padding, border) = (child_style.padding(), child_style.border());
    let resolve = |value: LengthPercentageAuto| value.maybe_resolve(Some(room)).unwrap_or(0.0);
    let mut margins = Edges {
        left: resolve(margin.left),
        right: resolve(margin.right),
        top: resolve(margin.top),
        bottom: resolve(margin.bottom),
    };
    let auto_margins = (margin.left.is_auto(), margin.right.is_auto());
    let lead = padding.top.resolve_or_zero(Some(room)) + border.top.resolve_or_zero(Some(room));
    let end_edge =
        padding.bottom.resolve_or_zero(Some(room)) + border.bottom.resolve_or_zero(Some(room));
    let auto_width = child_style.size().width == Dimension::auto();
    // An automatic width fills the column between the margins, within the
    // minimum and maximum widths.
    let inline_insets = padding.left.resolve_or_zero(Some(room))
        + padding.right.resolve_or_zero(Some(room))
        + border.left.resolve_or_zero(Some(room))
        + border.right.resolve_or_zero(Some(room));
    let border_box = |width: f32| {
        if child_style.box_sizing() == TaffyBoxSizing::BorderBox {
            width
        } else {
            width + inline_insets
        }
    };
    let (min_width, max_width) = (child_style.min_size().width, child_style.max_size().width);
    let filled = (room - margins.left - margins.right)
        .min(
            max_width
                .maybe_resolve(Some(room))
                .map_or(f32::INFINITY, border_box),
        )
        .max(min_width.maybe_resolve(Some(room)).map_or(0.0, border_box))
        .max(inline_insets);
    tree.nodes[child].cache.clear();
    let input = LayoutInput {
        run_mode: RunMode::PerformLayout,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size {
            width: auto_width.then_some(filled),
            height: None,
        },
        known_dimensions_are_definite: Size {
            width: true,
            height: false,
        },
        parent_size: Size {
            width: Some(room),
            height: content_height,
        },
        available_space: Size {
            width: AvailableSpace::Definite(room),
            height: AvailableSpace::MaxContent,
        },
        vertical_margins_are_collapsible: Line::FALSE,
    };
    let output = tree.compute_child_layout(NodeId::from(child), input);
    let mut output_block = output.size.height;
    // Auto margins share the room the child leaves in its column, none when
    // it overflows (CSS 2, 10.3.3).
    let free = (room - output.size.width - margins.left - margins.right).max(0.0);
    match auto_margins {
        (true, true) => (margins.left, margins.right) = (free / 2.0, free / 2.0),
        (true, false) => margins.left = free,
        (false, true) => margins.right = free,
        (false, false) => {}
    }
    // A column container of its own takes, in each of its pieces, the
    // content of as many columns of that length as it has.
    let nested = nested_columns(tree, index, child, output.size.width, room);
    if let Some(nested) = &nested {
        output_block = nested.length / nested.context.column_count as f32;
    }
    let lines = if nested.is_none() && has_rendered_children(tree, child) {
        let root = layout_node(tree, child).ifc.as_ref()?;
        (root.boxes.is_empty() && root.generated_blocks.is_empty()).then_some(())?;
        let lines = root.lines.as_ref()?;
        Some(
            lines
                .lines
                .iter()
                .map(|line| {
                    let start = lead + line.block_offset();
                    (start, start + line.block_size())
                })
                .collect::<Vec<_>>(),
        )
    } else {
        None
    };
    lines.as_deref().is_none_or(finite).then_some(())?;
    // An empty box lets its margins collapse through it with those of its
    // siblings, which this strategy does not do.
    if lines.is_none() && output_block <= 0.0 && (margins.top != 0.0 || margins.bottom != 0.0) {
        return None;
    }
    let node = layout_node(tree, child);
    let monolithic = node.size_containment.height;
    Some(Item {
        child,
        size: Size {
            width: output.size.width,
            height: output_block,
        },
        block: output_block,
        margin: margins,
        block_margins: (margins.top, margins.bottom),
        break_before: node.break_before == BreakBetween::Column,
        break_after: node.break_after == BreakBetween::Column,
        avoid_inside: matches!(
            node.break_inside,
            BreakInside::Avoid | BreakInside::AvoidColumn
        ),
        // Nothing breaks a box with size containment, as in Chromium, not
        // even between its lines.
        monolithic,
        lines: lines.filter(|_| !monolithic),
        end_edge,
        orphans: node.paragraph_orphans.max(1),
        widows: node.paragraph_widows.max(1),
        spanner,
        float: None,
        wrapper: wrapper_of(tree, index, child),
        nested,
    })
}

/// The columns of a column container in the stream of the rows, which
/// break it at the end of each column of the rows like any box: each piece
/// of it holds its own columns, filled with what is left of its content.
#[derive(Clone, Debug)]
pub(super) struct NestedColumns {
    /// Its columns, across its content box.
    context: FragmentationContext,
    /// The children it holds, which its columns cut anywhere.
    children: Vec<usize>,
    /// Where its content box starts along the inline axis.
    left: f32,
    /// The length of its content in one column.
    length: f32,
}

/// The children of `child`, a column container in the stream of the rows of
/// the container `index` that its columns may hold as in Chromium: one
/// whose block size follows its balanced content, with no column height
/// of its own, no block-axis borders or padding and no column container
/// inside, whose children are boxes cut anywhere and nothing else.
fn nested_children(tree: &LayoutSession<'_>, index: usize, child: usize) -> Option<Vec<usize>> {
    let node = layout_node(tree, child);
    let style = tree.nodes.multicol_style(child)?;
    let css = style_of(tree, child);
    (node.is_in_document()
        && node.display() == DisplayValue::Block
        && node.layout_position() == Position::Static
        && !css.float().is_floated()
        && css.overflow().x == Overflow::Visible
        && css.overflow().y == Overflow::Visible
        && !node.has_before_or_after_content
        && node.used_writing_mode == tree.nodes[index].used_writing_mode
        && style.horizontal
        && !style.rows.is_active()
        && !style.height_definite
        && style.column_fill == ColumnFillValue::Balance
        && css.size().height.is_auto()
        && css.min_size().height.is_auto()
        && css.max_size().height.is_auto()
        && node.break_inside == BreakInside::Auto
        && node.break_before == BreakBetween::Auto
        && node.break_after == BreakBetween::Auto
        && !spanning::is_spanner(tree, child)
        && !lineless::has_block_edge_decorations(&css)
        // A block size that the content does not set is not its share.
        && !node.size_containment.height
        && css.aspect_ratio().is_none()
        && !multicol_has_nested_descendant(tree, child)
        && !multicol_has_out_of_flow_descendant(tree, child))
    .then_some(())?;
    let children = lineless::supported(tree, child, false)?;
    children
        .iter()
        .all(|&nested| !spanning::is_spanner(tree, nested))
        .then_some(children)
}

/// The columns of `child`, laid out `width` wide in a column `room` wide,
/// when it is a column container that the rows break as in Chromium (see
/// [`nested_children`]).
fn nested_columns(
    tree: &LayoutSession<'_>,
    index: usize,
    child: usize,
    width: f32,
    room: f32,
) -> Option<NestedColumns> {
    let style = tree.nodes.multicol_style(child)?;
    let children = nested_children(tree, index, child)?;
    let length = lineless::even_length(tree, &children)?;
    let css = style_of(tree, child);
    let (padding, border) = (css.padding(), css.border());
    let left = padding.left.resolve_or_zero(Some(room)) + border.left.resolve_or_zero(Some(room));
    let right =
        padding.right.resolve_or_zero(Some(room)) + border.right.resolve_or_zero(Some(room));
    let context = FragmentationContext::resolve((width - left - right).max(0.0), None, style)?;
    (context.column_count > 0).then_some(NestedColumns {
        context,
        children,
        left,
        length,
    })
}

/// Record the fragments of the container `index` and of the boxes in its
/// columns where `arrangement` puts `items`, with the rules in the gaps of
/// its rows.
fn record(
    tree: &mut LayoutSession<'_>,
    index: usize,
    (items, arrangement): (&[Item], &Arrangement),
    context: FragmentationContext,
    insets: Edges<f32>,
    size: Size<f32>,
) -> Option<Edges<f32>> {
    tree.fragment_tree.retire_previous_roots(index);
    let container = tree.fragment_tree.try_push(LayoutFragment {
        node_id: index,
        parent: None,
        fragmentainer: 0,
        rect: FragmentRect {
            x: 0.0,
            y: 0.0,
            width: size.width,
            height: size.height,
        },
        fragmentainer_clip: None,
        fragment_index: 0,
        fragment_count: 1,
        line_start: None,
        line_end: None,
    })?;
    // The container is one box, not a slice of a box broken across outer
    // columns.
    if let Some(results) = tree.nodes.existing_column_results_mut(index) {
        results.multicol_rows.clear();
    }
    let boxes = Boxes {
        records: vec![(container, Point::ZERO)],
        breaks: None,
        top: insets.top,
    };
    record_in(
        tree,
        index,
        (items, arrangement),
        context,
        insets,
        size,
        &boxes,
    )
}

/// The boxes of a container that hold its rows: its one box, or one in each
/// outer fragmentainer that it is broken across.
struct Boxes {
    /// The record of each box, with where the box stands from the first.
    records: Vec<(usize, Point<f32>)>,
    /// Where the outer fragmentainers end, when there is more than one box.
    breaks: Option<OuterBreaks>,
    /// Where the content box starts in the first box.
    top: f32,
}

impl Boxes {
    /// The box that holds what starts at `offset` along the block axis from
    /// the top of the content box.
    fn of(&self, offset: f32) -> usize {
        self.breaks
            .map_or(0, |breaks| breaks.index_of(offset))
            .min(self.records.len() - 1)
    }

    /// Where `offset` lies in the box `index`. The content of a box after
    /// the first goes on from its top, as the box has no block-start padding
    /// or border.
    fn y(&self, index: usize, offset: f32) -> f32 {
        match self.breaks {
            Some(breaks) if index > 0 => offset - breaks.start(index),
            _ => self.top + offset,
        }
    }
}

/// [`record`] in the boxes `boxes` of the container, whose records exist:
/// the fragments of the boxes in its columns, and the rules in the gaps of
/// its rows. How far the columns reach from the first box.
fn record_in(
    tree: &mut LayoutSession<'_>,
    index: usize,
    (items, arrangement): (&[Item], &Arrangement),
    context: FragmentationContext,
    insets: Edges<f32>,
    size: Size<f32>,
    boxes: &Boxes,
) -> Option<Edges<f32>> {
    let column_width = context.column_width;
    let content_width = (size.width - insets.left - insets.right).max(0.0);
    let column_left = |column: usize| insets.left + context.column_offset_x(column);
    let rows = &arrangement.rows;
    // The box that holds each row, and where the row starts in it.
    let row_box = |row: usize| {
        let at = boxes.of(rows[row].start);
        (at, boxes.y(at, rows[row].start))
    };
    let mut reach = Edges {
        left: 0.0f32,
        right: size.width,
        top: 0.0f32,
        bottom: size.height,
    };
    // A wrapper takes, in each column, the block range its blocks take there.
    let mut wrapper_ranges: Vec<(usize, usize, usize, f32, f32)> = Vec::new();
    for placed in &arrangement.placed {
        let item = &items[placed.piece.item];
        let Some(wrapper) = item.wrapper else {
            continue;
        };
        let start = placed.start + placed.piece.top;
        // A spanner splits its wrapper, which takes no room in its row: an
        // empty fragment of the wrapper holds the spanner, so that it paints
        // with the rest of the wrapper's content.
        let end = if item.spanner {
            start
        } else {
            start + placed.piece.size
        };
        let key = (wrapper, placed.row, placed.piece.column);
        match wrapper_ranges
            .iter_mut()
            .find(|range| (range.0, range.1, range.2) == key)
        {
            Some(range) => (range.3, range.4) = (range.3.min(start), range.4.max(end)),
            None => wrapper_ranges.push((wrapper, placed.row, placed.piece.column, start, end)),
        }
    }
    let mut wrapper_origins: Vec<(usize, Point<f32>)> = Vec::new();
    // The fragment of each wrapper in each column and where it stands.
    let mut wrapper_fragments: Vec<((usize, usize, usize), usize, FragmentRect)> = Vec::new();
    for (position, &(wrapper, row, column, start, end)) in wrapper_ranges.iter().enumerate() {
        let own: Vec<_> = wrapper_ranges
            .iter()
            .filter(|range| range.0 == wrapper)
            .collect();
        let fragment_index = own
            .iter()
            .position(|range| (range.1, range.2) == (row, column))
            .unwrap_or(0);
        let (at, row_top) = row_box(row);
        let rect = FragmentRect {
            x: column_left(column),
            y: row_top + start - rows[row].start,
            width: column_width,
            height: end - start,
        };
        let (parent, origin) = boxes.records[at];
        let record = tree.fragment_tree.try_push(LayoutFragment {
            node_id: wrapper,
            parent: Some(parent),
            fragmentainer: rows[row].first_column + column,
            rect,
            fragmentainer_clip: None,
            fragment_index,
            fragment_count: own.len(),
            line_start: None,
            line_end: None,
        })?;
        wrapper_fragments.push(((wrapper, row, column), record, rect));
        if fragment_index == 0 {
            let mut layout = tree.nodes[wrapper].layout;
            layout.order = items
                .iter()
                .position(|item| item.wrapper == Some(wrapper))
                .unwrap_or(position) as u32;
            layout.size = Size {
                width: column_width,
                height: own.iter().map(|range| range.4 - range.3).sum(),
            };
            layout.padding = Edges::default();
            layout.border = Edges::default();
            layout.margin = Edges::default();
            layout.location = Point {
                x: origin.x + rect.x,
                y: origin.y + rect.y,
            };
            tree.set_unrounded_layout(NodeId::from(wrapper), &layout);
            wrapper_origins.push((wrapper, layout.location));
        }
    }
    for (order, item) in items.iter().enumerate() {
        let own: Vec<Placed> = arrangement
            .placed
            .iter()
            .copied()
            .filter(|placed| placed.piece.item == order)
            .collect();
        let first = *own.first()?;
        let whole = item.block_size();
        let room = if item.spanner {
            content_width
        } else {
            column_width
        };
        // Where the child stands across its column, or across the container
        // for a spanner: past its inline-start margin.
        let inline_offset = if context.rtl {
            room - item.margin.right - item.size.width
        } else {
            item.margin.left
        };
        let left_of = |placed: &Placed| {
            if item.spanner {
                insets.left
            } else {
                column_left(placed.piece.column)
            }
        };
        let mut layout = tree.nodes[item.child].layout;
        layout.order = order as u32;
        layout.size = item.size;
        let child_style = style_of(tree, item.child);
        layout.padding = child_style.padding().resolve_or_zero(Some(room));
        layout.border = child_style.border().resolve_or_zero(Some(room));
        layout.margin = item.margin;
        let (first_box, first_top) = row_box(first.row);
        let first_origin = boxes.records[first_box].1;
        layout.location = Point {
            x: first_origin.x + left_of(&first) + inline_offset,
            y: first_origin.y + first_top + first.piece.origin,
        };
        // A box in a wrapper stands where it does in the wrapper.
        if let Some(&(_, origin)) = wrapper_origins
            .iter()
            .find(|(wrapper, _)| Some(*wrapper) == item.wrapper)
        {
            layout.location.x -= origin.x;
            layout.location.y -= origin.y;
        }
        tree.set_unrounded_layout(NodeId::from(item.child), &layout);
        // A box broken between columns paints as the whole box clipped to
        // each column, so a paragraph draws its lines where they lie in it.
        let sliced = own.len() > 1 && (item.lines.is_some() || has_block_edge_insets(&layout));
        let mut text_fragments = Vec::new();
        // The columns of a column container are filled first, so that
        // nothing is recorded when they do not fit the fragment budget; the
        // records of its own layout then give way to its pieces.
        let nested = match &item.nested {
            Some(nested) => {
                let lengths: Vec<f32> = own.iter().map(|placed| placed.piece.size).collect();
                let placed = place_nested_columns(tree, nested, &lengths)?;
                tree.fragment_tree.retire_previous_roots(item.child);
                Some((nested, placed))
            }
            None => None,
        };
        let mut item_records = Vec::with_capacity(own.len());
        for (order_in_item, placed) in own.iter().enumerate() {
            let piece = placed.piece;
            let x = left_of(placed) + inline_offset;
            let (at, row_top) = row_box(placed.row);
            // The part of the box that the piece shows in its column.
            let shown = FragmentRect {
                x,
                y: row_top + piece.top,
                width: item.size.width,
                height: piece.size,
            };
            let rect = if sliced {
                FragmentRect {
                    y: row_top + piece.origin,
                    height: whole,
                    ..shown
                }
            } else {
                shown
            };
            extend(&mut reach, shown);
            // A box in a wrapper hangs from the wrapper's fragment in its
            // column, from where that fragment stands.
            let (parent, shift) = item
                .wrapper
                .and_then(|wrapper| {
                    wrapper_fragments
                        .iter()
                        .find(|(key, _, _)| *key == (wrapper, placed.row, piece.column))
                })
                .map_or((boxes.records[at].0, (0.0, 0.0)), |&(_, record, rect)| {
                    (record, (rect.x, rect.y))
                });
            let clip = (own.len() > 1).then(|| {
                let column_x = left_of(placed);
                // A piece the box goes on after ends where it does, which
                // may be short of the column end; the last one shows what
                // overflows the box too.
                let block = if order_in_item + 1 < own.len() {
                    piece.top + piece.size
                } else {
                    rows[placed.row].length.max(piece.top + piece.size)
                };
                FragmentRect {
                    x: column_x.min(x) - shift.0,
                    y: row_top - shift.1,
                    width: (x + item.size.width).max(column_x + room) - column_x.min(x),
                    height: block,
                }
                .into()
            });
            let fragment = LayoutFragment {
                node_id: item.child,
                parent: Some(parent),
                fragmentainer: rows[placed.row].first_column + piece.column,
                rect: FragmentRect {
                    x: rect.x - shift.0,
                    y: rect.y - shift.1,
                    ..rect
                },
                fragmentainer_clip: clip,
                fragment_index: order_in_item,
                fragment_count: own.len(),
                line_start: piece.lines.map(|(start, _)| start),
                line_end: piece.lines.map(|(_, end)| end),
            };
            item_records.push((tree.fragment_tree.try_push(fragment)?, shown));
            // Each piece paints the whole box placed at its column, where
            // its lines already are: the range only names the column.
            if let Some((line_start, line_end)) = piece.lines {
                text_fragments.push(MulticolTextFragment {
                    line_start,
                    line_end,
                    fragmentainer: rows[placed.row].first_column + piece.column,
                    x: 0.0,
                    y: 0.0,
                });
            }
        }
        if let Some((nested, placed)) = nested {
            record_nested_columns(tree, item.child, nested, placed, &item_records)?;
        }
        if !text_fragments.is_empty()
            && let Some(root) = tree.nodes[item.child].ifc.as_mut()
        {
            root.multicol_fragments = Some(text_fragments);
            root.multicol_fragment_origins_recorded = true;
            root.multicol_fragment_physical_offsets = true;
        }
    }
    // Rules go in the gaps between two columns of a row that both hold
    // content (CSS Multi-column 1 §4.3), across the row's block size.
    let mut gaps = Vec::new();
    for (row_index, row) in rows.iter().enumerate() {
        let occupied: std::collections::BTreeSet<usize> = arrangement
            .placed
            .iter()
            .filter(|placed| {
                placed.row == row_index
                    && placed.piece.size > 0.0
                    && !items[placed.piece.item].spanner
            })
            .map(|placed| placed.piece.column)
            .collect();
        // A spanner is a row of its own, with no columns.
        if arrangement
            .placed
            .iter()
            .any(|placed| placed.row == row_index && items[placed.piece.item].spanner)
        {
            continue;
        }
        // Every gap is kept with whether content flanks it; the visibility
        // of the rules decides which gaps draw (CSS Gaps 1 section 3.4).
        let columns = occupied.last().map_or(context.column_count, |&last| {
            context.column_count.max(last + 1)
        });
        for column in 0..columns.saturating_sub(1) {
            let middle = if context.rtl {
                -context.column_gap / 2.0
            } else {
                column_width + context.column_gap / 2.0
            };
            let (at, row_top) = row_box(row_index);
            // The rule of the last row of an outer column that the rows
            // go on after runs to the end of that column, as in
            // Chromium.
            let length = match boxes.breaks {
                Some(breaks)
                    if rows
                        .get(row_index + 1)
                        .is_some_and(|next| boxes.of(next.start) > at) =>
                {
                    row.length.max(breaks.end(at) - row.start)
                }
                _ => row.length,
            };
            gaps.push(crate::node::RowColumnGap {
                middle: column_left(column) + middle,
                top: row_top,
                length,
                fragmentainer: tree.fragment_tree.fragments[boxes.records[at].0].fragmentainer,
                occupied: (occupied.contains(&column), occupied.contains(&(column + 1))),
                columns: [column, column + 1].map(|column| {
                    let left = column_left(column);
                    (left, left + column_width)
                }),
            });
        }
    }
    tree.nodes.column_results_mut(index).row_column_gaps = Some(gaps);
    // Row rules go in the gaps between two rows of columns in the same box;
    // a spanner is a row of its own and has none.
    let spans = |row: usize| {
        arrangement
            .placed
            .iter()
            .any(|placed| placed.row == row && items[placed.piece.item].spanner)
    };
    let mut row_gaps = Vec::new();
    for row_index in 1..rows.len() {
        let (previous_at, previous_top) = row_box(row_index - 1);
        let (at, top) = row_box(row_index);
        if at == previous_at && !spans(row_index - 1) && !spans(row_index) {
            let end = previous_top + rows[row_index - 1].length;
            row_gaps.push((
                (end + top) / 2.0,
                tree.fragment_tree.fragments[boxes.records[at].0].fragmentainer,
            ));
        }
    }
    tree.nodes.column_results_mut(index).column_row_gaps = row_gaps;
    // How far the columns reach, past the container where they overflow it.
    Some(reach)
}

/// The pieces of the children of a column container in its columns, each
/// of its pieces `lengths` long holding its own columns of that length,
/// which go on with the content the earlier ones leave. The last column
/// takes what rounding leaves. `None` past the fragment budget.
fn place_nested_columns(
    tree: &LayoutSession<'_>,
    nested: &NestedColumns,
    lengths: &[f32],
) -> Option<Vec<lineless::RowPiece>> {
    let count = nested.context.column_count;
    let columns = lengths.len() * count;
    let height_of = |column: usize| {
        if column + 1 >= columns {
            f32::INFINITY
        } else {
            lengths[column / count]
        }
    };
    let max_pieces = tree
        .fragment_tree
        .limit
        .saturating_sub(tree.fragment_tree.fragments.len());
    lineless::place_evenly(tree, &nested.children, &height_of, max_pieces)
}

/// Record the pieces `placed` (see [`place_nested_columns`]) of the
/// children of the column container `child`, whose own pieces have the
/// records and rects `pieces`, in the columns of `nested`.
fn record_nested_columns(
    tree: &mut LayoutSession<'_>,
    child: usize,
    nested: &NestedColumns,
    placed: Vec<lineless::RowPiece>,
    pieces: &[(usize, FragmentRect)],
) -> Option<()> {
    let count = nested.context.column_count;
    let first = pieces.first()?.1;
    let mut groups: Vec<crate::fragment::MulticolGroup> = Vec::with_capacity(pieces.len());
    let mut start = 0.0f32;
    for &(record, rect) in pieces {
        groups.push(crate::fragment::MulticolGroup {
            context: FragmentationContext {
                origin_x: nested.left,
                origin_y: 0.0,
                available_height: Some(rect.height),
                column_index: tree.fragment_tree.fragments[record].fragmentainer,
                ..nested.context
            },
            height: rect.height,
            occupied: std::collections::BTreeSet::new(),
            slice: Some((start, start + rect.height)),
            run_start: None,
            min_height: 0.0,
        });
        start += rect.height;
    }
    for piece in placed {
        let (at, column) = (piece.column / count, piece.column % count);
        let (record, box_rect) = pieces[at];
        let node = nested.children[piece.entry];
        let layout = tree.nodes[node].layout;
        let column_x = nested.left + nested.context.column_offset_x(column);
        let rect = FragmentRect {
            x: column_x + lineless::inline_offset(tree, node, nested.context, layout.size.width),
            y: piece.y,
            width: layout.size.width,
            height: piece.height,
        };
        // The clip holds the column and all of the child, which its inline
        // offset may push past the column.
        let clip_x = column_x.min(rect.x);
        let clip = FragmentRect {
            x: clip_x,
            y: 0.0,
            width: (rect.x + rect.width).max(column_x + nested.context.column_width) - clip_x,
            height: box_rect.height,
        };
        tree.fragment_tree.try_push(LayoutFragment {
            node_id: node,
            parent: Some(record),
            fragmentainer: at * count + column,
            rect,
            fragmentainer_clip: (piece.count > 1).then_some(clip.into()),
            fragment_index: piece.index,
            fragment_count: piece.count,
            line_start: None,
            line_end: None,
        })?;
        if piece.height > 0.0 {
            groups[at].occupied.insert(column);
        }
        if piece.index == 0 {
            tree.nodes[node].layout.location = Point {
                x: box_rect.x - first.x + rect.x,
                y: box_rect.y - first.y + rect.y,
            };
            leave_block_offset_to_painter(tree, node);
        }
    }
    // The groups of its own layout give way to those of its pieces.
    let results = tree.nodes.column_results_mut(child);
    results.multicol_groups.clear();
    results.multicol_rows = groups;
    Some(())
}

/// Whether a box has border or padding on either end of the block axis,
/// which its pieces slice.
fn has_block_edge_insets(layout: &BoxLayout) -> bool {
    layout.border.top + layout.padding.top > 0.0
        || layout.border.bottom + layout.padding.bottom > 0.0
}
