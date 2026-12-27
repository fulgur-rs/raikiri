use super::convert::{FromTaffy, IntoTaffy};
use raikiri_layout_geometry::{Edges, Size};
use raikiri_layout_style::values::Direction;
use raikiri_layout_style::{LayoutStyleView, TaffyStyle, ToTaffy};
use smol_str::SmolStr;
use taffy::{DetailedGridInfo, DetailedLayoutInfo, GridItemStyle};

/// The grid lines an item of a grid occupies, as 1-based line numbers: the
/// item spans the rows from `row_start` up to, not including, `row_end`, and
/// the columns from `column_start` up to, not including, `column_end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GridItemLines {
    pub(crate) row_start: u16,
    pub(crate) row_end: u16,
    pub(crate) column_start: u16,
    pub(crate) column_end: u16,
}

/// Where a grid track starts and ends along its axis.
pub(crate) type TrackExtent = (f32, f32);

/// How many rows a grid has before, in and after its explicit grid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct GridRowCounts {
    /// The implicit rows before the explicit grid.
    pub(crate) negative_implicit: u16,
    /// The rows the template declares.
    pub(crate) explicit: u16,
    /// The implicit rows after the explicit grid.
    pub(crate) positive_implicit: u16,
}

/// What the grid algorithm reports about a grid container: where its tracks
/// are, which lines each item occupies, and what is needed to resolve the grid
/// area of an out-of-flow box.
///
/// It is the library's report, wrapped. The library hands it over once per
/// grid layout and takes it back when it positions the out-of-flow boxes of
/// the container, so the wrapper moves it without copying and the rest of the
/// layout reads it through the methods here.
///
/// A value that reports no tracks reads as an empty grid: no items, no
/// columns, no item area, and the padding box as the grid area of any
/// placement.
#[derive(Debug)]
pub(crate) struct GridInfo(DetailedLayoutInfo<SmolStr>);

impl GridInfo {
    /// The report of a container that has none.
    pub(crate) const NONE: Self = Self(DetailedLayoutInfo::None);

    /// The report of the grid algorithm for a grid container.
    #[inline]
    pub(crate) fn new(grid: DetailedGridInfo<SmolStr>) -> Self {
        Self(DetailedLayoutInfo::Grid(Box::new(grid)))
    }

    /// The report as the library's type, for the library to read.
    #[inline]
    pub(super) fn detailed(&self) -> &DetailedLayoutInfo<SmolStr> {
        &self.0
    }

    /// The grid the report describes, if it describes one.
    #[inline]
    fn grid(&self) -> Option<&DetailedGridInfo<SmolStr>> {
        match &self.0 {
            DetailedLayoutInfo::Grid(grid) => Some(grid),
            DetailedLayoutInfo::None => None,
        }
    }

    /// The extent of each column and each row track, implicit ones included,
    /// relative to the container's border box, in the order of the tracks.
    pub(crate) fn track_extents(&self) -> (Vec<TrackExtent>, Vec<TrackExtent>) {
        let extents = |positions: &[taffy::Line<f32>]| {
            positions
                .iter()
                .map(|line| (line.start, line.end))
                .collect::<Vec<_>>()
        };
        self.grid().map_or_else(Default::default, |grid| {
            (
                extents(&grid.columns.positions),
                extents(&grid.rows.positions),
            )
        })
    }

    /// The number of columns, implicit ones included.
    pub(crate) fn column_count(&self) -> usize {
        self.grid().map_or(0, |grid| grid.columns.positions.len())
    }

    /// The grid lines of each item, in source order of the items in flow.
    pub(crate) fn items(&self) -> impl ExactSizeIterator<Item = GridItemLines> + '_ {
        self.grid()
            .map_or(&[][..], |grid| grid.items.as_slice())
            .iter()
            .map(|item| GridItemLines {
                row_start: item.row_start,
                row_end: item.row_end,
                column_start: item.column_start,
                column_end: item.column_end,
            })
    }

    /// How far the rows reach, from the start of the first to the end of the
    /// last, gaps included; `None` without rows.
    pub(crate) fn row_extent(&self) -> Option<f32> {
        let rows = &self.grid()?.rows.positions;
        Some(rows.last()?.end - rows.first()?.start)
    }

    /// How many rows the grid has before, in and after its explicit grid.
    pub(crate) fn row_counts(&self) -> GridRowCounts {
        let rows = self.grid().map(|grid| &grid.rows);
        GridRowCounts {
            negative_implicit: rows.map_or(0, |rows| rows.negative_implicit_tracks),
            explicit: rows.map_or(0, |rows| rows.explicit_tracks),
            positive_implicit: rows.map_or(0, |rows| rows.positive_implicit_tracks),
        }
    }

    /// The size of the grid area of the item `index`, which is the extent of
    /// the tracks the item spans without the gaps around them.
    pub(crate) fn item_area_size(&self, index: usize) -> Option<Size<f32>> {
        let (_, size) = self.grid()?.item_grid_area(index)?;
        Some(Size::from_taffy(size))
    }

    /// The extent of the grid area of the item `index` along the inline axis
    /// of the container, from its inline start to its inline end, relative to
    /// the border box of the container: the columns the item spans without
    /// the gaps around them.
    pub(crate) fn item_inline_range(&self, index: usize) -> Option<(f32, f32)> {
        let (start, size) = self.grid()?.item_grid_area(index)?;
        Some((start.x, start.x + size.width))
    }

    /// The extent of the grid area of the item `index` along the block axis of
    /// the container, from its block start to its block end, measured from the
    /// block-start edge of the border box of the container: the rows the item
    /// spans without the gaps around them.
    pub(crate) fn item_block_range(&self, index: usize) -> Option<(f32, f32)> {
        let (start, size) = self.grid()?.item_grid_area(index)?;
        Some((start.y, start.y + size.height))
    }

    /// The grid area that the grid placement of the out-of-flow box `style`
    /// resolves to, relative to the border box of the container.
    ///
    /// `padding_box` is the padding box of the container and `direction` its
    /// inline direction.
    pub(crate) fn resolve_absolute_grid_area(
        &self,
        style: &LayoutStyleView<'_>,
        direction: Direction,
        padding_box: Edges<f32>,
    ) -> Edges<f32> {
        self.grid().map_or(padding_box, |grid| {
            let style = TaffyStyle::new(*style);
            Edges::from_taffy(grid.resolve_absolute_grid_area(
                style.grid_row(),
                style.grid_column(),
                direction.to_taffy(),
                padding_box.into_taffy(),
            ))
        })
    }
}
