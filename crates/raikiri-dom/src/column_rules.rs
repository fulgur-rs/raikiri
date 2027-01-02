//! Producer-owned column rule geometry shared by native and page painters.

use crate::Document;
use crate::fragment::{FragmentationContext, MulticolGroup};
use crate::gap_decorations::{GapAxis, GapIndex, GapRuleRect};
use raikiri_style::property::{BorderColor, BorderStyle, CssColor, PositionValue};
use raikiri_style::{CascadeResult, ComputedValues};
use raikiri_traits::{LayoutError, NodeId, PaintClip, PaintRect};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// One gap decoration (a column rule of a multicolumn container, or a column
/// or row rule of a grid or flex container) with producer-resolved geometry
/// and used paint values.
///
/// Page events use page-local CSS pixels. The native layout seam returns a
/// rectangle relative to the owning container's border-box origin.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ColumnRule {
    /// Multicolumn container owning the rule and its clip/opacity context.
    pub owner: NodeId,
    /// Physical rule rectangle; the rule consumes no layout space.
    pub rect: PaintRect,
    /// Used style, including the collapsed-border mapping of inset/outset.
    pub style: BorderStyle,
    /// Used color, with `currentcolor` resolved against the owning container.
    pub color: CssColor,
    /// Origin of the complete rule along its length before page slicing, in
    /// the same space as `rect`.
    pub pattern_origin: f32,
    /// Complete rule length, preserving the pattern across page slices.
    pub pattern_height: f32,
    /// Whether the rule runs along the physical y axis; otherwise it runs
    /// along the x axis and its thickness is its height.
    pub vertical: bool,
    pub(crate) overflow_chain: Option<usize>,
    pub(crate) fragmentainer_clip: Option<PaintClip>,
}

impl ColumnRule {
    pub(crate) fn new(owner: usize, rule: GapRuleRect, values: &ComputedValues) -> Self {
        let rect = rule.rect;
        let (style, color) = crate::gap_decorations::rule_style_color(values, rule.axis, rule.gap);
        Self {
            owner: NodeId::new(owner as u64),
            pattern_origin: if rule.vertical { rect.y } else { rect.x },
            pattern_height: if rule.vertical {
                rect.height
            } else {
                rect.width
            },
            vertical: rule.vertical,
            overflow_chain: None,
            fragmentainer_clip: None,
            rect,
            style: match style {
                BorderStyle::Inset => BorderStyle::Ridge,
                BorderStyle::Outset => BorderStyle::Groove,
                style => style,
            },
            color: match color {
                BorderColor::Resolved(color) => color,
                _ => values.color,
            },
        }
    }
}

struct Group {
    origin: (f32, f32),
    height: f32,
    context: FragmentationContext,
    occupied: BTreeSet<usize>,
}

/// One rule rectangle centered in the gap after `column`: the gap midpoint
/// is the column's inline offset plus a full column width and half the gap
/// (minus half the gap in a right-to-left container).
/// Shared by retained groups, fresh groups, and page projection so the three
/// stay in agreement.
fn column_rule_rect(
    origin_x: f32,
    origin_y: f32,
    context: &FragmentationContext,
    column: usize,
    width: f32,
    height: f32,
) -> PaintRect {
    // The gap follows the column in the inline direction: to its right in a
    // left-to-right container and to its left in a right-to-left one.
    let gap_center = if context.rtl {
        -context.column_gap / 2.0
    } else {
        context.column_width + context.column_gap / 2.0
    };
    let center = origin_x + context.column_offset_x(column) + gap_center;
    PaintRect::new(center - width / 2.0, origin_y, width, height)
}

/// The column rule of a multicolumn container in `rect`, running down the
/// page when `vertical`, shortened by its insets at the content edges; `None`
/// when the insets leave nothing of it.
fn inset_column_rule(
    values: &ComputedValues,
    rect: PaintRect,
    vertical: bool,
    gap: GapIndex,
) -> Option<GapRuleRect> {
    let mut rect = rect;
    // A gap whose rule style is `none` or `hidden` has no rule.
    if (if vertical { rect.width } else { rect.height }) <= 0.0 {
        return None;
    }
    if vertical {
        let (top, bottom) =
            crate::gap_decorations::column_rule_extent(values, (rect.y, rect.y + rect.height))?;
        rect.y = top;
        rect.height = bottom - top;
    } else {
        let (left, right) =
            crate::gap_decorations::column_rule_extent(values, (rect.x, rect.x + rect.width))?;
        rect.x = left;
        rect.width = right - left;
    }
    Some(GapRuleRect::column(rect, vertical, gap))
}

/// Retain rules from the final column placements without reshaping or balancing.
/// Source scans and retained rectangles share the layout work cap.
pub(crate) fn prepare(
    document: &Document,
    cascade: &CascadeResult,
) -> Result<BTreeMap<usize, Vec<GapRuleRect>>, LayoutError> {
    if !document.nodes.iter().enumerate().any(|(index, node)| {
        (node.is_multicol_container()
            && crate::gap_decorations::has_gap_rules(&cascade.computed[index]))
            || document.nodes.gap_layout(index).is_some()
            || (node.formatting_context == crate::node::FormattingContext::Flex
                && crate::gap_decorations::has_gap_rules(&cascade.computed[index]))
    }) {
        return Ok(BTreeMap::new());
    }
    let limit = document.fragment_tree.work_limit(document.nodes.len());
    let mut remaining = limit.saturating_sub(document.fragment_tree.break_flow_work_used);
    let mut charge = |amount: usize| -> Result<(), LayoutError> {
        remaining = remaining
            .checked_sub(amount)
            .ok_or(LayoutError::FragmentLimitExceeded { limit })?;
        Ok(())
    };
    charge(
        document
            .nodes
            .len()
            .saturating_mul(2)
            .saturating_add(document.fragment_tree.fragments.len()),
    )?;
    let mut groups = BTreeMap::<usize, Group>::new();
    // The rules of vertical containers, which layout placed in their gaps.
    let mut result = BTreeMap::new();
    let mut parent_owners = vec![None; document.nodes.len()];
    let fragmented: HashSet<_> = document
        .fragment_tree
        .fragments
        .iter()
        .map(|fragment| fragment.node_id)
        .collect();
    let mut stack = vec![(document.root, None)];
    while let Some((node_id, parent_owner)) = stack.pop() {
        let node = &document.nodes[node_id];
        if !node.is_in_document() || node.is_display_none() {
            continue;
        }
        let values = &cascade.computed[node_id];
        let out_of_flow = matches!(
            node.position(),
            PositionValue::Absolute | PositionValue::Fixed
        );
        let parent_owner = if out_of_flow { None } else { parent_owner };
        parent_owners[node_id] = parent_owner;
        let layout = node.layout;
        let origin = (
            layout.border.left + layout.padding.left,
            layout.border.top + layout.padding.top,
        );
        let content_width = layout.content_box_width().max(0.0);
        let height = layout.content_box_height().max(0.0);
        // Layout places the columns of a vertical container one under
        // another and records the gaps between them.
        let columns = document.nodes.column_results(node_id);
        let vertical = node.used_writing_mode.is_vertical();
        if node.is_multicol_container()
            && vertical
            && crate::gap_decorations::has_gap_rules(values)
            && !columns.vertical_column_gaps.is_empty()
        {
            charge(columns.vertical_column_gaps.len())?;
            result.insert(
                node_id,
                columns
                    .vertical_column_gaps
                    .iter()
                    .filter_map(|&(x, middle, length, gap)| {
                        let width =
                            crate::gap_decorations::rule_width(values, GapAxis::Column, gap);
                        inset_column_rule(
                            values,
                            PaintRect::new(x, middle - width / 2.0, length, width),
                            false,
                            gap,
                        )
                    })
                    .collect(),
            );
        }
        // Layout places the rows of the columns of a horizontal container
        // with a column height or that wraps, and records their gaps.
        if node.is_multicol_container()
            && !vertical
            && crate::gap_decorations::has_gap_rules(values)
            && let Some(gaps) = columns
                .row_column_gaps
                .as_ref()
                .filter(|gaps| !gaps.is_empty() || !columns.column_row_gaps.is_empty())
        {
            charge(gaps.len().saturating_add(columns.column_row_gaps.len()))?;
            let rules = document.column_and_row_rules(
                node_id,
                values,
                gaps.iter(),
                &columns.column_row_gaps,
            );
            charge(rules.len())?;
            if !rules.is_empty() {
                result.insert(node_id, rules);
            }
        }
        // Grid containers record their tracks and items; the lines of a flex
        // container are found from where its items are.
        let flex_layout = (node.formatting_context == crate::node::FormattingContext::Flex
            && crate::gap_decorations::has_gap_rules(values))
        .then(|| flex_gap_layout(document, cascade, node_id, origin, (content_width, height)));
        // The gaps are built piece by piece before any rule comes out; a
        // container whose pieces the work left cannot pay for draws none
        // rather than failing the layout.
        if let Some(gap_layout) = flex_layout.as_ref().or(document.nodes.gap_layout(node_id))
            && charge(gap_layout.work()).is_ok()
        {
            let rules = crate::gap_decorations::rules(gap_layout, values, layout.size.width);
            charge(rules.len())?;
            if !rules.is_empty() {
                result.insert(node_id, rules);
            }
        }
        let owner = if let Some(style) = document.nodes.multicol_style(node_id) {
            if style.horizontal
                // Rows of columns record their own gaps, none or some.
                && columns.row_column_gaps.is_none()
                && !vertical
                && crate::gap_decorations::has_gap_rules(values)
                && height > 0.0
                && let Some(context) =
                    FragmentationContext::resolve(content_width, Some(height), style)
            {
                groups.insert(
                    node_id,
                    Group {
                        origin,
                        height,
                        context,
                        occupied: BTreeSet::new(),
                    },
                );
                Some(node_id)
            } else {
                None
            }
        } else {
            parent_owner
        };
        if let Some(group) = owner.and_then(|owner| groups.get_mut(&owner))
            && let Some(ranges) = node.ifc_multicol_fragments()
        {
            charge(ranges.len())?;
            for range in ranges
                .iter()
                .filter(|range| range.line_start < range.line_end)
            {
                group.occupied.insert(range.fragmentainer);
            }
        }
        // IFC ranges already include atomic content. Only the foundational
        // box flow needs a fallback for placements without fragment records.
        if let Some(parent_owner) = parent_owner
            && let Some(group) = groups.get_mut(&parent_owner)
            && document.parent_of(node_id) == Some(parent_owner)
            && !document.nodes[parent_owner].is_ifc_root()
            && !fragmented.contains(&node_id)
            && layout.size.width > 0.0
            && layout.size.height > 0.0
        {
            // An ordinary, unfragmented block flow only occupies its first
            // column.
            group.occupied.insert(0);
        }
        stack.extend(node.children.iter().rev().map(|&child| (child, owner)));
    }
    for fragment in &document.fragment_tree.fragments {
        if fragment.line_start.is_none()
            && fragment.rect.height > 0.0
            && fragment.rect.width > 0.0
            && let Some(group) =
                parent_owners[fragment.node_id].and_then(|owner| groups.get_mut(&owner))
        {
            group.occupied.insert(fragment.fragmentainer);
        }
    }
    for (owner, group) in groups {
        // A nested container that continues in later outer columns keeps one
        // row of its columns per outer column; its rules follow those rows.
        let retained_groups = if document
            .nodes
            .column_results(owner)
            .multicol_groups
            .is_empty()
        {
            &document.nodes.column_results(owner).multicol_rows
        } else {
            &document.nodes.column_results(owner).multicol_groups
        };
        if !retained_groups.is_empty() {
            let values = &cascade.computed[owner];
            let mut rules = Vec::new();
            for retained in retained_groups {
                let count = column_span(retained.context.column_count, &retained.occupied);
                charge(count.saturating_add(1))?;
                if retained.height <= 0.0 {
                    continue;
                }
                let occupied = |column: usize| retained.occupied.contains(&column);
                let gaps = count.saturating_sub(1);
                for column in 0..gaps {
                    if crate::gap_decorations::multicol_gap_visible(
                        values,
                        (occupied(column), occupied(column + 1)),
                    ) {
                        charge(1)?;
                        let gap = GapIndex::new(column, gaps, false);
                        rules.extend(inset_column_rule(
                            values,
                            column_rule_rect(
                                retained.context.origin_x,
                                retained.context.origin_y,
                                &retained.context,
                                column,
                                crate::gap_decorations::rule_width(values, GapAxis::Column, gap),
                                retained.height,
                            ),
                            true,
                            gap,
                        ));
                    }
                }
            }
            if !rules.is_empty() {
                result.insert(owner, rules);
            }
            continue;
        }
        let values = &cascade.computed[owner];
        let mut rules = Vec::new();
        let occupied = |column: usize| group.occupied.contains(&column);
        let gaps = column_span(group.context.column_count, &group.occupied).saturating_sub(1);
        for column in 0..gaps {
            charge(1)?;
            let gap = GapIndex::new(column, gaps, false);
            if crate::gap_decorations::multicol_gap_visible(
                values,
                (occupied(column), occupied(column + 1)),
            ) {
                // The rule runs the height of the container, less its insets
                // at the content edges.
                rules.extend(inset_column_rule(
                    &cascade.computed[owner],
                    column_rule_rect(
                        group.origin.0,
                        group.origin.1,
                        &group.context,
                        column,
                        crate::gap_decorations::rule_width(values, GapAxis::Column, gap),
                        group.height,
                    ),
                    true,
                    gap,
                ));
            }
        }
        if !rules.is_empty() {
            result.insert(owner, rules);
        }
    }
    Ok(result)
}

/// The gap layout of the flex container `node_id` from the places of its
/// in-flow items, whose content box starts at `origin` and is `size` large.
fn flex_gap_layout(
    document: &Document,
    cascade: &CascadeResult,
    node_id: usize,
    origin: (f32, f32),
    size: (f32, f32),
) -> crate::gap_decorations::GapLayout {
    use crate::gap_decorations::{FlexItemExtents, FlexLinePlacement};
    let x = (origin.0, origin.0 + size.0);
    let y = (origin.1, origin.1 + size.1);
    let values = &cascade.computed[node_id];
    let vertical = crate::layout::dispatch::block_right_to_left(document, node_id);
    let placement = FlexLinePlacement::new(values, size, vertical);
    // The flex items in the order the container places them: the children
    // of a `display: contents` child stand in for it, and a run of text
    // makes one anonymous item.
    let children = document.layout_child_ids(node_id).filter(|&child| {
        let node = &document.nodes[child];
        !node.is_display_none()
            && !matches!(
                node.position(),
                PositionValue::Absolute | PositionValue::Fixed
            )
    });
    let items: Vec<FlexItemExtents> = children
        .map(|child| {
            let node = &document.nodes[child];
            let layout = node.layout;
            // An anonymous item, such as the one of a `::before`, has no
            // computed values of its own here and is placed as one of text.
            let item = cascade.computed.get(child);
            // A relative offset moves the item without moving its line.
            let (dx, dy) = item
                .filter(|item| {
                    item.position == PositionValue::Relative
                        && !node.needs_relative_block_paint_offset
                })
                .map_or((0.0, 0.0), |item| relative_offset(item, size));
            let (left, top) = (layout.location.x - dx, layout.location.y - dy);
            let horizontal = (
                left - layout.margin.left,
                left + layout.size.width + layout.margin.right,
            );
            let vertical = (
                top - layout.margin.top,
                top + layout.size.height + layout.margin.bottom,
            );
            let edges = crate::gap_decorations::flex_item_cross_edges(values, item, &placement);
            let (main, cross) = if placement.horizontal {
                (horizontal, vertical)
            } else {
                (vertical, horizontal)
            };
            FlexItemExtents { main, cross, edges }
        })
        .collect();
    if placement.horizontal {
        crate::gap_decorations::flex_layout(placement, x, y, &items)
    } else {
        crate::gap_decorations::flex_layout(placement, y, x, &items)
    }
}

/// The columns of a row of `count` columns whose content fills the
/// `occupied` ones, past the last of which content overflows into more.
fn column_span(count: usize, occupied: &BTreeSet<usize>) -> usize {
    occupied
        .last()
        .map_or(count, |&last| count.max(last.saturating_add(1)))
}

/// How far relative positioning moves a box with computed `values` whose
/// containing block is `basis` large: `left` wins over `right` and `top` over
/// `bottom` (CSS 2.1 §9.4.3).
fn relative_offset(values: &ComputedValues, basis: (f32, f32)) -> (f32, f32) {
    let px = crate::margin_boxes::length_or_auto_px;
    let x = px(&values.left, basis.0).or(px(&values.right, basis.0).map(|right| -right));
    let y = px(&values.top, basis.1).or(px(&values.bottom, basis.1).map(|bottom| -bottom));
    (x.unwrap_or(0.0), y.unwrap_or(0.0))
}

impl Document {
    /// The column rules in the column `gaps` and the row rules in the
    /// `row_gaps` of the rows of columns of `owner`, relative to the box that
    /// holds them, in the order they paint.
    fn column_and_row_rules<'a>(
        &self,
        owner: usize,
        values: &ComputedValues,
        gaps: impl Iterator<Item = &'a crate::node::RowColumnGap>,
        row_gaps: &[(f32, usize)],
    ) -> Vec<GapRuleRect> {
        let layout = self.nodes[owner].layout;
        let left = layout.border.left + layout.padding.left;
        let rules = crate::gap_decorations::multicol_rows_rules(
            values,
            gaps,
            row_gaps,
            (left, left + layout.content_box_width().max(0.0)),
        );
        crate::gap_decorations::order(values, rules)
    }

    /// The rules of the row of a nested column container's columns in outer
    /// column `fragmentainer`, relative to that row's box.
    /// The row of a continued nested container `owner` in outer column
    /// `fragmentainer`.
    fn row_in(&self, owner: usize, fragmentainer: usize) -> Option<&MulticolGroup> {
        // Layout records one row per outer column from the first row's on,
        // so the row is found by its offset from the first.
        let rows = &self.nodes.column_results(owner).multicol_rows;
        rows.first()
            .and_then(|first| fragmentainer.checked_sub(first.context.column_index))
            .and_then(|row| rows.get(row))
            .filter(|row| row.context.column_index == fragmentainer)
    }

    fn row_column_rules(
        &self,
        owner: usize,
        values: &ComputedValues,
        fragmentainer: usize,
    ) -> Vec<GapRuleRect> {
        // Rows of columns of a height of their own record their gaps, in the
        // box of each outer column that holds them.
        if let Some(gaps) = &self.nodes.column_results(owner).row_column_gaps {
            let row_gaps: Vec<_> = self
                .nodes
                .column_results(owner)
                .column_row_gaps
                .iter()
                .copied()
                .filter(|gap| gap.1 == fragmentainer)
                .collect();
            return self.column_and_row_rules(
                owner,
                values,
                gaps.iter().filter(|gap| gap.fragmentainer == fragmentainer),
                &row_gaps,
            );
        }
        self.row_in(owner, fragmentainer)
            .into_iter()
            .flat_map(|row| {
                let gaps = column_span(row.context.column_count, &row.occupied).saturating_sub(1);
                (0..gaps)
                    .filter(|&column| {
                        crate::gap_decorations::multicol_gap_visible(
                            values,
                            (
                                row.occupied.contains(&column),
                                row.occupied.contains(&(column + 1)),
                            ),
                        )
                    })
                    .filter_map(move |column| {
                        let gap = GapIndex::new(column, gaps, false);
                        inset_column_rule(
                            values,
                            column_rule_rect(
                                row.context.origin_x,
                                row.context.origin_y,
                                &row.context,
                                column,
                                crate::gap_decorations::rule_width(values, GapAxis::Column, gap),
                                row.height,
                            ),
                            true,
                            gap,
                        )
                    })
            })
            .collect()
    }

    /// The rules painted in the box of `owner` recorded by layout fragment
    /// `fragment`, relative to that box. A nested container continued in
    /// later outer columns has a box per row of its columns, and each box
    /// draws the rules of its own row.
    #[doc(hidden)]
    pub fn fragment_column_rules(
        &self,
        cascade: &CascadeResult,
        owner: usize,
        fragment: Option<usize>,
    ) -> Vec<ColumnRule> {
        let rows = &self.nodes.column_results(owner).multicol_rows;
        let Some(first) = rows.first() else {
            return self.column_rules(cascade, owner).collect();
        };
        // A box painted without a record of its own is the first row's.
        let fragmentainer = fragment
            .and_then(|index| self.fragment_tree.fragments.get(index))
            .filter(|fragment| fragment.node_id == owner)
            .map_or(first.context.column_index, |fragment| {
                fragment.fragmentainer
            });
        let values = &cascade.computed[owner];
        self.row_column_rules(owner, values, fragmentainer)
            .into_iter()
            .map(|rect| ColumnRule::new(owner, rect, values))
            .collect()
    }

    /// Where the box of `owner` recorded by layout fragment `fragment` lies
    /// in the whole box it is a slice of: its block offset from the whole
    /// box's block start, and the whole box's block size. The boxes of a
    /// nested container continued in later outer columns, one per row of its
    /// columns, are slices, and so are the pieces of a paragraph broken
    /// between its lines at the column ends; any other box gives `None`.
    #[doc(hidden)]
    pub fn fragment_block_slice(
        &self,
        owner: usize,
        fragment: Option<usize>,
    ) -> Option<(f32, f32)> {
        let rows = &self.nodes.column_results(owner).multicol_rows;
        if rows.is_empty() {
            return self.paragraph_block_slice(owner, fragment?);
        }
        let total = rows.last()?.slice?.1;
        // A box painted without a record of its own is the first row's.
        let fragmentainer = fragment
            .and_then(|index| self.fragment_tree.fragments.get(index))
            .filter(|fragment| fragment.node_id == owner)
            .map_or(rows.first()?.context.column_index, |fragment| {
                fragment.fragmentainer
            });
        let (start, _) = self.row_in(owner, fragmentainer)?.slice?;
        Some((start, total))
    }

    /// The slice of a paragraph that piece `fragment` paints, when layout
    /// placed the lines of `owner` in the columns piece by piece: the pieces
    /// before it, stitched together, come above it, less the edge its box
    /// begins above its column with.
    fn paragraph_block_slice(&self, owner: usize, fragment: usize) -> Option<(f32, f32)> {
        let fragment = self.fragment_tree.fragments.get(fragment)?;
        let root = self.nodes[owner].ifc.as_ref()?;
        let pieces = &root.multicol_piece_extents;
        if fragment.node_id != owner
            || fragment.fragment_count < 2
            || pieces.len() != fragment.fragment_count
        {
            return None;
        }
        let mut start = 0.0;
        let mut total = 0.0;
        for (index, piece) in pieces.iter().enumerate() {
            let (extent, lead) = (*piece)?;
            if index == fragment.fragment_index {
                start = total - lead;
            }
            total += extent;
        }
        Some((start, total))
    }

    /// Producer-computed rules relative to the owner's border-box origin.
    #[doc(hidden)]
    pub fn column_rules<'a>(
        &'a self,
        cascade: &'a CascadeResult,
        owner: usize,
    ) -> impl Iterator<Item = ColumnRule> + 'a {
        self.column_rules
            .get(&owner)
            .into_iter()
            .flatten()
            .copied()
            .map(move |rect| ColumnRule::new(owner, rect, &cascade.computed[owner]))
    }
}

pub(crate) type PageColumnRules = BTreeMap<u32, BTreeMap<NodeId, Vec<ColumnRule>>>;

/// Prepare bounded page slices atomically with the rest of page projection.
pub(crate) fn project(
    document: &Document,
    cascade: &CascadeResult,
    pages: &[crate::page_projection::records::PageFragment],
    work: &mut crate::layout::ProjectionWork<'_, '_>,
) -> Result<PageColumnRules, LayoutError> {
    let mut result = PageColumnRules::new();
    if document.column_rules.is_empty() {
        return Ok(result);
    }
    // Whether each owner's rules run down the container in order, so that a
    // page box only visits the rules that reach its page. A long container
    // has a box on every page, and visiting all of its rules on each one
    // would cost the page count times the rule count.
    let mut ordered = std::collections::HashMap::<usize, bool>::new();
    for page in pages {
        work.charge(page.items.len())?;
        for item in &page.items {
            if item.kind == crate::page_projection::records::PageFragmentKind::Text {
                continue;
            }
            let owner = item.node_id.0 as usize;
            let Some(source) = document.column_rules.get(&owner) else {
                continue;
            };
            let values = &cascade.computed[owner];
            if values.visibility != raikiri_style::property::Visibility::Visible {
                continue;
            }
            // A nested container continued in later outer columns has one
            // box per row; each box draws the rules of its own row.
            let row_rules: Vec<GapRuleRect>;
            let source = if document
                .nodes
                .column_results(owner)
                .multicol_rows
                .is_empty()
            {
                source.as_slice()
            } else {
                row_rules = document.row_column_rules(owner, values, item.fragmentainer as usize);
                row_rules.as_slice()
            };
            let in_order = document
                .nodes
                .column_results(owner)
                .multicol_rows
                .is_empty()
                && match ordered.entry(owner) {
                    std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        // The ordering check reads every rule once per owner.
                        work.charge(source.len())?;
                        *entry.insert(source.windows(2).all(|pair| {
                            let (a, b) = (pair[0].rect, pair[1].rect);
                            a.y <= b.y && a.y + a.height <= b.y + b.height
                        }))
                    }
                };
            let page_end = page.content_box.y + page.content_box.height;
            let source = if in_order {
                // Rules ending above the page and rules starting below it
                // are skipped; the ones between are clipped as usual.
                let top = |rule: &GapRuleRect| rule.rect.y + item.box_y + page.content_box.y;
                let first = source
                    .partition_point(|rule| top(rule) + rule.rect.height <= page.content_box.y);
                let source = &source[first..];
                &source[..source.partition_point(|rule| top(rule) < page_end)]
            } else {
                source
            };
            work.charge(source.len())?;
            for &source_rule in source {
                let rect = source_rule.rect;
                let mut rule = ColumnRule::new(
                    owner,
                    GapRuleRect {
                        rect: PaintRect::new(
                            rect.x + item.rect.x + page.content_box.x,
                            rect.y + item.box_y + page.content_box.y,
                            rect.width,
                            rect.height,
                        ),
                        ..source_rule
                    },
                    values,
                );
                let start = rule.rect.y.max(page.content_box.y);
                let end = (rule.rect.y + rule.rect.height)
                    .min(page.content_box.y + page.content_box.height);
                if end <= start {
                    continue;
                }
                rule.rect.y = start;
                rule.rect.height = end - start;
                rule.overflow_chain = item.own_overflow_source.or(item.overflow_chain);
                rule.fragmentainer_clip =
                    crate::Fragment::new(item, page.content_box).fragmentainer_clip();
                result
                    .entry(page.page_index)
                    .or_default()
                    .entry(item.node_id)
                    .or_default()
                    .push(rule);
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
