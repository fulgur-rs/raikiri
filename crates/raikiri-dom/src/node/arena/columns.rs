use super::{BoxKey, NodeArena};
use crate::fragment::{MulticolGroup, MulticolStyle};
use crate::gap_decorations::GapLayout;
use crate::layout::box_sparse_table::BoxSparseTable;
use crate::node::RowColumnGap;
use std::sync::LazyLock;

#[derive(Clone, Debug, Default)]
pub(super) struct Columns {
    styles: BoxSparseTable<MulticolStyle>,
    results: BoxSparseTable<ColumnResults>,
    gaps: BoxSparseTable<GapLayout>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ColumnResults {
    /// Column groups retained by layout, including their occupied slots.
    pub(crate) multicol_groups: Vec<MulticolGroup>,
    /// The rows of columns of a nested column container that continues in
    /// later columns of its outer container, one per outer column. Only
    /// column rules read them.
    pub(crate) multicol_rows: Vec<MulticolGroup>,
    /// The gaps between the columns of a multicol container in a vertical
    /// writing mode, which run along the physical x axis: for each, the left
    /// edge, the middle along the y axis and the length, relative to the
    /// border box, and which gap of its row it is. Column rules are drawn in
    /// them.
    pub(crate) vertical_column_gaps: Vec<(f32, f32, f32, crate::gap_decorations::GapIndex)>,
    /// The gaps between the columns of the rows of a horizontal container
    /// that `column-height` or `column-wrap` gives rows, every gap of every
    /// row; `None` when the columns of the container do not form rows.
    pub(crate) row_column_gaps: Option<Vec<RowColumnGap>>,
    /// The gaps between the rows of columns of such a container that lie in
    /// the same box: the physical y of the middle of the gap, from the border
    /// box of that box, with its fragmentainer. Row rules are drawn in them.
    pub(crate) column_row_gaps: Vec<(f32, usize)>,
}

static EMPTY: LazyLock<ColumnResults> = LazyLock::new(ColumnResults::default);

impl Columns {
    pub(super) fn clear_icb(&mut self) {
        self.styles.remove(BoxKey::InitialContainingBlock);
        self.results.remove(BoxKey::InitialContainingBlock);
        self.gaps.remove(BoxKey::InitialContainingBlock);
    }

    pub(super) fn clear_tables(&mut self) {
        self.styles.clear_tables();
        self.results.clear_tables();
        self.gaps.clear_tables();
    }

    pub(super) fn clear_cells(&mut self) {
        self.styles.clear_cells();
        self.results.clear_cells();
        self.gaps.clear_cells();
    }
}

impl NodeArena {
    #[inline]
    pub(crate) fn multicol_style(&self, id: usize) -> Option<MulticolStyle> {
        if self.columns.styles.is_empty() {
            return None;
        }
        self.columns.styles.get(self.box_key(id)?).copied()
    }

    #[inline]
    pub(crate) fn set_multicol_style(&mut self, id: usize, style: Option<MulticolStyle>) {
        if style.is_none() && !self[id].is_multicol_container() {
            return;
        }
        let key = self.box_key(id).expect("column style has a box");
        if let Some(style) = style {
            *self.columns.styles.get_or_insert_with(key, || style) = style;
        } else {
            self.columns.styles.remove(key);
        }
        self[id].has_columns = style.is_some();
    }

    #[inline]
    pub(crate) fn column_results(&self, id: usize) -> &ColumnResults {
        if self.columns.results.is_empty() {
            return &EMPTY;
        }
        self.box_key(id)
            .and_then(|key| self.columns.results.get(key))
            .unwrap_or(&EMPTY)
    }

    #[inline]
    pub(crate) fn column_results_mut(&mut self, id: usize) -> &mut ColumnResults {
        let key = self.box_key(id).expect("column results have a box");
        self.columns
            .results
            .get_or_insert_with(key, ColumnResults::default)
    }

    #[inline]
    pub(crate) fn existing_column_results_mut(&mut self, id: usize) -> Option<&mut ColumnResults> {
        if self.columns.results.is_empty() {
            return None;
        }
        self.columns.results.get_mut(self.box_key(id)?)
    }

    #[inline]
    pub(crate) fn clear_column_groups(&mut self, id: usize) {
        if let Some(results) = self.existing_column_results_mut(id) {
            results.multicol_groups.clear();
        }
    }

    #[inline]
    pub(crate) fn clear_column_groups_and_rows(&mut self, id: usize) {
        if let Some(results) = self.existing_column_results_mut(id) {
            results.multicol_groups.clear();
            results.multicol_rows.clear();
        }
    }

    #[inline]
    pub(crate) fn clear_source_column_results(&mut self) {
        self.columns.results.clear_sources();
    }

    #[inline]
    pub(crate) fn gap_layout(&self, id: usize) -> Option<&GapLayout> {
        if self.columns.gaps.is_empty() {
            return None;
        }
        self.columns.gaps.get(self.box_key(id)?)
    }

    #[inline]
    pub(crate) fn set_gap_layout(&mut self, id: usize, layout: Option<GapLayout>) {
        if layout.is_none() && self.columns.gaps.is_empty() {
            return;
        }
        let key = self.box_key(id).expect("gap layout has a box");
        if let Some(layout) = layout {
            if let Some(previous) = self.columns.gaps.get_mut(key) {
                *previous = layout;
            } else {
                self.columns.gaps.get_or_insert_with(key, || layout);
            }
        } else {
            self.columns.gaps.remove(key);
        }
    }

    #[inline]
    pub(crate) fn clear_gap_layouts(&mut self) {
        self.columns.gaps.clear();
    }

    #[inline]
    pub(crate) fn clear_source_gap_layouts(&mut self) {
        self.columns.gaps.clear_sources();
    }
}
