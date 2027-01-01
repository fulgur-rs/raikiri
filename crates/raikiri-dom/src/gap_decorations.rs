//! Gap decorations of grid and flex containers (CSS Gaps 1
//! <https://drafts.csswg.org/css-gaps-1/>).
//!
//! Layout records where the tracks, lines and items of a container lie
//! ([`GapLayout`]); this module turns that record and the container's rule
//! properties into the rectangles that are painted in its gaps.

use raikiri_style::ComputedValues;
use raikiri_style::property::{
    BorderColor, BorderStyle, GapRuleInsetSlot, GapRuleValueList, RuleBreak, RuleOverlap,
    RuleVisibilityItems, gap_rule_list_value,
};
use raikiri_style::resolve::ComputedLengthPercentageOrNormal;
use raikiri_traits::PaintRect;

/// The kind of gap a decoration is painted in: column rules decorate column
/// gaps and row rules row gaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GapAxis {
    /// A column gap, decorated by `column-rule-*`.
    Column,
    /// A row gap, decorated by `row-rule-*`.
    Row,
}

/// One painted gap decoration: its rectangle, the gap it is painted in, and
/// whether its line runs vertically.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GapRuleRect {
    pub(crate) rect: PaintRect,
    pub(crate) axis: GapAxis,
    /// Whether the line runs along the physical y axis, so that its
    /// thickness is its width.
    pub(crate) vertical: bool,
    /// The gap the rule is in, counted from the start of its axis, and the
    /// number of gaps there, which pick its values from value lists.
    pub(crate) gap: GapIndex,
}

/// A gap, counted from zero at the start of its axis, among `count` gaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct GapIndex {
    pub(crate) index: usize,
    pub(crate) count: usize,
}

impl GapIndex {
    /// Gap `index` of `count`, counted from the end when `reversed`.
    pub(crate) fn new(index: usize, count: usize, reversed: bool) -> Self {
        Self {
            index: if reversed {
                count.saturating_sub(index + 1)
            } else {
                index
            },
            count,
        }
    }
}

impl GapRuleRect {
    /// A column rule of a multicolumn container in `gap`, which runs along
    /// the block axis; the caller says whether that axis is the physical y
    /// axis.
    pub(crate) fn column(rect: PaintRect, vertical: bool, gap: GapIndex) -> Self {
        Self {
            rect,
            axis: GapAxis::Column,
            vertical,
            gap,
        }
    }
}

/// The used width of the rule of `axis` in `gap`: its value from
/// `*-rule-width`, or zero when `*-rule-style` there is `none` or
/// `hidden`.
pub(crate) fn rule_width(values: &ComputedValues, axis: GapAxis, gap: GapIndex) -> f32 {
    let (style, _) = rule_style_color(values, axis, gap);
    if matches!(style, BorderStyle::None | BorderStyle::Hidden) {
        return 0.0;
    }
    let row = usize::from(axis == GapAxis::Row);
    values
        .gap_rules
        .lists
        .as_ref()
        .and_then(|lists| lists.widths[row].as_deref())
        .and_then(|list| gap_rule_list_value(list, gap.index, gap.count))
        .copied()
        .unwrap_or_else(|| match axis {
            GapAxis::Column => values.column_rule.width().px(),
            GapAxis::Row => values.gap_rules.row_rule.width().px(),
        })
}

/// The `*-rule-style` and `*-rule-color` of the rule of `axis` in `gap`.
pub(crate) fn rule_style_color(
    values: &ComputedValues,
    axis: GapAxis,
    gap: GapIndex,
) -> (BorderStyle, BorderColor) {
    let row = usize::from(axis == GapAxis::Row);
    let single = match axis {
        GapAxis::Column => &values.column_rule,
        GapAxis::Row => &values.gap_rules.row_rule,
    };
    let lists = values.gap_rules.lists.as_deref();
    fn pick<T: Copy>(list: Option<&GapRuleValueList<T>>, gap: GapIndex, single: T) -> T {
        list.and_then(|list| gap_rule_list_value(list, gap.index, gap.count))
            .copied()
            .unwrap_or(single)
    }
    (
        pick(
            lists.and_then(|lists| lists.styles[row].as_ref()),
            gap,
            single.style(),
        ),
        pick(
            lists.and_then(|lists| lists.colors[row].as_ref()),
            gap,
            single.color,
        ),
    )
}

/// An item of a grid container: the tracks it spans, counted from zero,
/// with the end exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GridItemTracks {
    pub(crate) rows: (usize, usize),
    pub(crate) columns: (usize, usize),
}

/// A flex line: its extent across the container, and the main-axis extent of
/// the margin box of each of its items in main-axis order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FlexLineGeometry {
    pub(crate) cross: (f32, f32),
    pub(crate) items: Vec<(f32, f32)>,
}

/// Where the tracks or lines and the items of a container lie, for its gap
/// decorations, relative to its border box.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GapLayout {
    /// A grid container: the extent of each column and row track, in
    /// increasing order, and the tracks of each item.
    Grid {
        columns: Vec<(f32, f32)>,
        rows: Vec<(f32, f32)>,
        items: Vec<GridItemTracks>,
        /// Whether the columns run right to left.
        rtl: bool,
        /// For a container laid out on the axes of a vertical writing mode,
        /// whose extents are on those axes (the columns along the physical
        /// y axis), whether its block axis runs right to left.
        vertical: Option<bool>,
    },
    /// A flex container: its lines in increasing cross order, the main-axis
    /// extent of its content box, and whether the main axis is horizontal.
    Flex {
        main: (f32, f32),
        lines: Vec<FlexLineGeometry>,
        horizontal: bool,
        /// Whether the main axis is the inline axis, whose gaps between
        /// items are column gaps.
        row: bool,
        /// Whether the main axis runs toward smaller physical coordinates.
        main_reversed: bool,
        /// Whether the lines stack toward smaller physical coordinates.
        cross_reversed: bool,
    },
}

/// The record of a grid container laid out as `info`: its tracks in
/// increasing physical order, whatever the direction of its columns.
pub(crate) fn grid_layout(
    info: &crate::layout::taffy_adapter::GridInfo,
    rtl: bool,
    vertical: Option<bool>,
) -> GapLayout {
    let (mut columns, rows) = info.track_extents();
    let count = columns.len();
    let reversed = columns
        .first()
        .zip(columns.last())
        .is_some_and(|(first, last)| first.0 > last.0);
    if reversed {
        columns.reverse();
    }
    let items = info
        .items()
        .map(|lines| {
            let track = |line: u16| usize::from(line.max(1)) - 1;
            let (start, end) = (track(lines.column_start), track(lines.column_end));
            GridItemTracks {
                rows: (track(lines.row_start), track(lines.row_end)),
                columns: if reversed {
                    (count.saturating_sub(end), count.saturating_sub(start))
                } else {
                    (start, end)
                },
            }
        })
        .collect();
    GapLayout::Grid {
        columns,
        rows,
        items,
        rtl,
        vertical,
    }
}

impl GapLayout {
    /// How many pieces of gaps building the rules takes: one for each pair of
    /// a grid's tracks in either axis, one for each flex item and line.
    pub(crate) fn work(&self) -> usize {
        match self {
            Self::Grid { columns, rows, .. } => columns.len().saturating_mul(rows.len()),
            Self::Flex { lines, .. } => lines.iter().map(|line| line.items.len() + 1).sum(),
        }
    }
}

/// The margin box of a flex item along the main and the cross axis, and
/// whether its alignment puts it against the low and the high cross edge of
/// its line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FlexItemExtents {
    pub(crate) main: (f32, f32),
    pub(crate) cross: (f32, f32),
    pub(crate) edges: (bool, bool),
}

/// Whether a flex item with computed `item` values (`None` for an anonymous
/// item), in a container with computed `container` values, lies against the
/// low and the high physical edge of its line along the cross axis (CSS
/// Flexbox 1 §8.3). An item with an `auto` cross margin, or aligned otherwise
/// than to a line edge, lies against neither.
pub(crate) fn flex_item_cross_edges(
    container: &ComputedValues,
    item: Option<&ComputedValues>,
    placement: &FlexLinePlacement,
) -> (bool, bool) {
    use raikiri_style::property::{AlignSelfValue, FlexWrapValue, SelfAlignmentValue as A};
    use raikiri_style::resolve::ComputedLengthPercentageOrAuto::Auto;
    // An anonymous item takes the initial `align-self` and margins.
    let margins = item.map_or(Vec::new(), |item| {
        if placement.horizontal {
            vec![&item.margin.top, &item.margin.bottom]
        } else {
            vec![&item.margin.left, &item.margin.right]
        }
    });
    let align = match item.map(|item| item.align_self) {
        Some(AlignSelfValue::Value(align)) => align,
        _ => container.align_items,
    };
    // `start` and `end` follow the writing mode, which `wrap-reverse` does
    // not flip as it flips the flex-relative edges.
    let flex_relative = container.flex_wrap != FlexWrapValue::WrapReverse;
    let (start, end) = match align {
        _ if margins.iter().any(|margin| matches!(margin, Auto)) => (false, false),
        // A stretched item fills its line; one that cannot stretch falls
        // back to `flex-start`.
        A::Normal | A::Stretch | A::FlexStart => (true, false),
        A::Start if flex_relative => (true, false),
        A::FlexEnd => (false, true),
        A::End if flex_relative => (false, true),
        _ => (false, false),
    };
    if placement.cross_reversed {
        (end, start)
    } else {
        (start, end)
    }
}

/// How a flex container places its lines, read from its computed values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FlexLinePlacement {
    /// Whether the main axis is physically horizontal.
    pub(crate) horizontal: bool,
    /// Whether the main axis is the inline axis (`row` or `row-reverse`).
    pub(crate) row: bool,
    pub(crate) main_reversed: bool,
    pub(crate) cross_reversed: bool,
    /// The container may place its items on more than one line.
    pub(crate) wraps: bool,
    /// The lines share the free room across the container (`align-content`
    /// `normal` or `stretch`).
    pub(crate) stretch: bool,
    /// The used gap between the lines.
    pub(crate) cross_gap: f32,
}

impl FlexLinePlacement {
    /// The placement of the lines of a flex container whose content box is
    /// `(width, height)` large. `vertical` is `None` on horizontal axes, and
    /// on vertical ones whether the block axis runs from right to left.
    pub(crate) fn new(
        values: &ComputedValues,
        (width, height): (f32, f32),
        vertical: Option<bool>,
    ) -> Self {
        use raikiri_style::property::{
            ContentAlignmentValue, Direction, FlexDirectionValue, FlexWrapValue, WritingMode,
        };
        let row = !matches!(
            values.flex_direction,
            FlexDirectionValue::Column | FlexDirectionValue::ColumnReverse
        );
        // The inline axis runs down the page on vertical axes, up it in
        // `sideways-lr`, and the block axis toward the left in `vertical-rl`.
        let inline_reversed = (values.direction == Direction::Rtl)
            ^ (vertical.is_some() && values.writing_mode == WritingMode::SidewaysLr);
        let block_reversed = vertical.unwrap_or(false);
        let horizontal = row == vertical.is_none();
        let (main_flipped, cross_flipped) = if row {
            (inline_reversed, block_reversed)
        } else {
            (block_reversed, inline_reversed)
        };
        // Lines of a row stack along the block axis and are spaced by
        // `row-gap`, whatever the writing mode.
        let gap = if row {
            values.row_gap
        } else {
            values.column_gap
        };
        let cross_size = if horizontal { height } else { width };
        Self {
            horizontal,
            row,
            main_reversed: matches!(
                values.flex_direction,
                FlexDirectionValue::RowReverse | FlexDirectionValue::ColumnReverse
            ) ^ main_flipped,
            cross_reversed: (values.flex_wrap == FlexWrapValue::WrapReverse) ^ cross_flipped,
            wraps: values.flex_wrap != FlexWrapValue::NoWrap,
            stretch: matches!(
                values.align_content,
                ContentAlignmentValue::Normal | ContentAlignmentValue::Stretch
            ),
            cross_gap: match gap {
                ComputedLengthPercentageOrNormal::Normal => 0.0,
                gap => inset_offset(gap, Some(Crossing::painted(cross_size, 0.0))),
            },
        }
    }
}

/// The record of a flex container whose content box spans `main` along its
/// main axis and `cross` across it, with its in-flow `items` in the order
/// the container places them.
///
/// The container does not report its lines, so they are found from where
/// its items are: an item that does not follow the one before it along the
/// main axis starts a new line, and a line spans its items across the
/// container. Lines that share the free room grow by an equal part of it.
pub(crate) fn flex_layout(
    placement: FlexLinePlacement,
    main: (f32, f32),
    cross: (f32, f32),
    items: &[FlexItemExtents],
) -> GapLayout {
    const SAME_EDGE: f32 = 0.01;
    let mut lines: Vec<FlexLineGeometry> = Vec::new();
    // Where the items aligned to a line edge put the line's low and high
    // cross edges.
    let mut edges: Vec<(Option<f32>, Option<f32>)> = Vec::new();
    let mut previous: Option<(f32, f32)> = None;
    for item in items {
        let starts_line = previous.is_none_or(|previous| {
            placement.wraps
                && if placement.main_reversed {
                    item.main.1 > previous.0 + SAME_EDGE
                } else {
                    item.main.0 < previous.1 - SAME_EDGE
                }
        });
        previous = Some(item.main);
        if starts_line || lines.is_empty() {
            lines.push(FlexLineGeometry {
                cross: item.cross,
                items: Vec::new(),
            });
            edges.push((None, None));
        }
        let (line, edge) = (lines.len() - 1, edges.len() - 1);
        let line = &mut lines[line];
        line.items.push(item.main);
        line.cross = (
            line.cross.0.min(item.cross.0),
            line.cross.1.max(item.cross.1),
        );
        let edge = &mut edges[edge];
        let low = item.edges.0.then_some(item.cross.0);
        let high = item.edges.1.then_some(item.cross.1);
        edge.0 = low.into_iter().chain(edge.0).reduce(f32::min);
        edge.1 = high.into_iter().chain(edge.1).reduce(f32::max);
    }
    // The items of a line follow each other in placement order, which runs
    // toward smaller coordinates along a reversed main axis. A negative margin
    // can turn a margin box inside out, so they are not sorted by position.
    if placement.main_reversed {
        for line in &mut lines {
            line.items.reverse();
        }
    }
    let mut sorted: Vec<_> = lines.into_iter().zip(edges).collect();
    sorted.sort_by(|a, b| a.0.cross.0.total_cmp(&b.0.cross.0));
    let (mut lines, edges): (Vec<_>, Vec<_>) = sorted.into_iter().unzip();
    if !placement.wraps {
        // The only line of a single-line container spans its content box.
        for line in &mut lines {
            line.cross = cross;
        }
    } else if placement.stretch && !lines.is_empty() {
        // The lines fill the container, with an equal share of the room
        // their items leave each.
        let count = lines.len() as f32;
        let used: f32 = lines.iter().map(|line| line.cross.1 - line.cross.0).sum();
        let share =
            ((cross.1 - cross.0 - used - (count - 1.0) * placement.cross_gap) / count).max(0.0);
        let mut start = cross.0;
        for line in &mut lines {
            let size = line.cross.1 - line.cross.0 + share;
            line.cross = (start, start + size);
            start += size + placement.cross_gap;
        }
        // Items aligned to a line edge show where the stretched lines end,
        // which the share above only estimates: the items of a line may
        // already fill some of its stretched size.
        for index in 1..lines.len() {
            let known = edges[index - 1]
                .1
                .or(edges[index].0.map(|low| low - placement.cross_gap));
            if let Some(end) = known {
                lines[index - 1].cross.1 = end;
                lines[index].cross.0 = end + placement.cross_gap;
            }
        }
    }
    GapLayout::Flex {
        lines,
        main,
        horizontal: placement.horizontal,
        row: placement.row,
        main_reversed: placement.main_reversed,
        cross_reversed: placement.cross_reversed,
    }
}

/// Whether `values` paint any gap decoration.
pub(crate) fn has_gap_rules(values: &ComputedValues) -> bool {
    values.column_rule.width().px() > 0.0
        || values.gap_rules.row_rule.width().px() > 0.0
        || values.gap_rules.lists.is_some()
}

/// One piece of a gap between two junctions (or a junction and an end of the
/// gap), along the gap.
#[derive(Debug, Clone, Copy)]
struct Piece {
    start: f32,
    end: f32,
    /// An item spans across the gap here.
    covered: bool,
    /// The piece is painted under `*-rule-visibility-items`.
    visible: bool,
    /// Whether items on both sides of the gap span the junction after this
    /// piece (meaningful for all but the last piece).
    flanked_after: bool,
    /// The used width of the rule in the gap that crosses the junction after
    /// this piece, for `overlap-join` (meaningful for all but the last
    /// piece).
    crossing_after: f32,
    /// A painted segment of the crossing gap touches the junction after this
    /// piece (meaningful for all but the last piece).
    crossed_after: bool,
}

impl Piece {
    /// Whether this piece paints in a gap whose rule has a width and breaks
    /// under `rule_break`: an item spanning the gap hides it unless the rule
    /// runs unbroken.
    fn painted(&self, rule_break: RuleBreak) -> bool {
        self.visible && (!self.covered || rule_break == RuleBreak::None)
    }
}

/// A junction that an endpoint of a segment lies at.
#[derive(Debug, Clone, Copy)]
struct Crossing {
    /// The size of the junction along the gap.
    width: f32,
    /// The used width of the rule of the crossing gap.
    rule: f32,
    /// Another painted segment touches the junction, which makes the endpoint
    /// a junction endpoint rather than a cap.
    joined: bool,
}

impl Crossing {
    /// A junction crossed by a gap whose rule is `rule` wide, which is
    /// painted across the junction wherever it has a width.
    fn painted(width: f32, rule: f32) -> Self {
        Self {
            width,
            rule,
            joined: rule > 0.0,
        }
    }
}

/// A gap: its centerline and its pieces in increasing order along it.
struct Gap {
    center: f32,
    pieces: Vec<Piece>,
    /// Which gap of its axis this is.
    index: GapIndex,
}

/// The rule properties of one axis.
struct AxisRules<'a> {
    values: &'a ComputedValues,
    axis: GapAxis,
    rule_break: RuleBreak,
    /// Insets in the order edge-start, edge-end, interior-start, interior-end.
    insets: [ComputedLengthPercentageOrNormal; 4],
    /// The start of the gap is at its larger physical coordinate.
    reversed: bool,
}

impl AxisRules<'_> {
    /// The used width of the rule in `gap`.
    fn width_at(&self, gap: GapIndex) -> f32 {
        rule_width(self.values, self.axis, gap)
    }
}

fn axis_rules(values: &ComputedValues, axis: GapAxis, reversed: bool) -> AxisRules<'_> {
    use GapRuleInsetSlot::*;
    let rules = &values.gap_rules;
    let (rule_break, slots) = match axis {
        GapAxis::Column => (
            rules.column_break,
            [
                ColumnEdgeStart,
                ColumnEdgeEnd,
                ColumnInteriorStart,
                ColumnInteriorEnd,
            ],
        ),
        GapAxis::Row => (
            rules.row_break,
            [RowEdgeStart, RowEdgeEnd, RowInteriorStart, RowInteriorEnd],
        ),
    };
    AxisRules {
        values,
        axis,
        rule_break,
        insets: slots.map(|slot| rules.inset(slot)),
        reversed,
    }
}

/// The used offset of an endpoint inward (toward the other end of its
/// segment): `crossing` is the junction it lies at, or `None` at an edge of
/// the container.
fn inset_offset(inset: ComputedLengthPercentageOrNormal, crossing: Option<Crossing>) -> f32 {
    // Percentages resolve against the junction, cap or not.
    let basis = crossing.map_or(0.0, |crossing| crossing.width);
    match inset {
        ComputedLengthPercentageOrNormal::Px(px) => px,
        ComputedLengthPercentageOrNormal::Percent(percent) => percent / 100.0 * basis,
        ComputedLengthPercentageOrNormal::Calc(calc) => calc.px + calc.percent / 100.0 * basis,
        // `overlap-join` reaches into a junction by half of it and half the
        // rule crossing it, and is zero at a cap (CSS Gaps 1 section 5.4).
        ComputedLengthPercentageOrNormal::Normal => match crossing {
            Some(crossing) if crossing.joined => -(crossing.width / 2.0 + crossing.rule / 2.0),
            _ => 0.0,
        },
    }
}

/// The painted extents along `gap` under `rules`, before the rule width is
/// applied across it.
fn gap_segments(gap: &Gap, rules: &AxisRules) -> Vec<(f32, f32)> {
    let pieces = &gap.pieces;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    if rules.rule_break == RuleBreak::None {
        // One segment runs the length of the gap, when it has any pieces.
        runs.extend(pieces.len().checked_sub(1).map(|last| (0, last)));
    } else {
        let mut index = 0;
        while index < pieces.len() {
            if pieces[index].covered {
                index += 1;
                continue;
            }
            let first = index;
            while index + 1 < pieces.len()
                && !pieces[index + 1].covered
                && (rules.rule_break != RuleBreak::Intersection || pieces[index].flanked_after)
            {
                index += 1;
            }
            runs.push((first, index));
            index += 1;
        }
    }
    // Within a decoration segment, only the runs of visible pieces paint.
    let mut painted = Vec::new();
    for (first, last) in runs {
        let mut index = first;
        while index <= last {
            if !pieces[index].visible {
                index += 1;
                continue;
            }
            let run_first = index;
            while index < last && pieces[index + 1].visible {
                index += 1;
            }
            painted.push((run_first, index));
            index += 1;
        }
    }
    painted
        .into_iter()
        .filter_map(|(first, last)| {
            // An end at a junction joins there when the crossing gap or the
            // rest of this one paints at it.
            // Only a crossing rule that paints there adds its width.
            let crossing = |piece: &Piece, width: f32, rest_painted: bool| Crossing {
                width,
                rule: if piece.crossed_after {
                    piece.crossing_after
                } else {
                    0.0
                },
                joined: piece.crossed_after || rest_painted,
            };
            let low_crossing = (first > 0).then(|| {
                let before = &pieces[first - 1];
                crossing(
                    before,
                    pieces[first].start - before.end,
                    before.painted(rules.rule_break),
                )
            });
            let high_crossing = (last + 1 < pieces.len()).then(|| {
                crossing(
                    &pieces[last],
                    pieces[last + 1].start - pieces[last].end,
                    pieces[last + 1].painted(rules.rule_break),
                )
            });
            inset_range(
                (pieces[first].start, pieces[last].end),
                low_crossing,
                high_crossing,
                rules,
            )
        })
        .collect()
}

/// Apply the insets of `rules` to the extent `range` of a segment whose ends
/// lie at the junctions `low_crossing` and `high_crossing`, or at an edge of
/// the container where those are `None`.
fn inset_range(
    (low, high): (f32, f32),
    low_crossing: Option<Crossing>,
    high_crossing: Option<Crossing>,
    rules: &AxisRules,
) -> Option<(f32, f32)> {
    // The physically lower end is the start of the gap unless the gap runs
    // backward.
    let (low_side, high_side) = if rules.reversed { (1, 0) } else { (0, 1) };
    // Interior insets apply at junctions that another painted segment
    // touches, edge insets at the other ends (CSS Gaps 1 section 5.4).
    let slot = |side: usize, crossing: Option<Crossing>| {
        let joined = crossing.is_some_and(|crossing| crossing.joined);
        rules.insets[side + if joined { 2 } else { 0 }]
    };
    let low = low + inset_offset(slot(low_side, low_crossing), low_crossing);
    let high = high - inset_offset(slot(high_side, high_crossing), high_crossing);
    (high > low).then_some((low, high))
}

/// Push the rectangle of the single segment along `gap` whose ends lie at
/// the junctions `low_crossing` and `high_crossing`.
#[allow(clippy::too_many_arguments)]
fn push_segment(
    out: &mut Vec<GapRuleRect>,
    gap: &Gap,
    rules: &AxisRules,
    axis: GapAxis,
    vertical: bool,
    low_crossing: Option<Crossing>,
    high_crossing: Option<Crossing>,
) {
    let pieces = &gap.pieces;
    let width = rules.width_at(gap.index);
    if width <= 0.0 || pieces.is_empty() {
        return;
    }
    if let Some(range) = inset_range(
        (pieces[0].start, pieces[pieces.len() - 1].end),
        low_crossing,
        high_crossing,
        rules,
    ) {
        out.push(rule_rect(gap, range, width, axis, vertical));
    }
}

fn rule_rect(
    gap: &Gap,
    (low, high): (f32, f32),
    width: f32,
    axis: GapAxis,
    vertical: bool,
) -> GapRuleRect {
    let center = gap.center;
    let across = center - width / 2.0;
    let rect = if vertical {
        PaintRect::new(across, low, width, high - low)
    } else {
        PaintRect::new(low, across, high - low, width)
    };
    GapRuleRect {
        rect,
        axis,
        vertical,
        gap: gap.index,
    }
}

/// Push the rectangles of `gap` for `rules` along the axis that runs
/// vertically when `vertical`.
fn push_gap(
    out: &mut Vec<GapRuleRect>,
    gap: &Gap,
    rules: &AxisRules,
    axis: GapAxis,
    vertical: bool,
) {
    let width = rules.width_at(gap.index);
    if width <= 0.0 {
        return;
    }
    for range in gap_segments(gap, rules) {
        out.push(rule_rect(gap, range, width, axis, vertical));
    }
}

/// The column and row rules of the rows of columns of a multicolumn
/// container. `gaps` are the gaps between the columns of its rows and
/// `row_gaps` the centers of the gaps between rows that lie in the same box,
/// each with the fragmentainer of that box; `inline` spans its content box.
///
/// The gaps between the columns of a row end at the gaps between rows, which
/// are junctions for both: a column rule takes its interior insets there,
/// and a row rule meets the gaps between the columns above and below it.
pub(crate) fn multicol_rows_rules<'a>(
    values: &ComputedValues,
    gaps: impl Iterator<Item = &'a crate::node::RowColumnGap>,
    row_gaps: &[(f32, usize)],
    inline: (f32, f32),
) -> Vec<GapRuleRect> {
    use raikiri_style::property::Direction;
    const SAME: f32 = 0.01;
    let rtl = values.direction == Direction::Rtl;
    let mut column_rules = axis_rules(values, GapAxis::Column, false);
    let mut row_rules = axis_rules(values, GapAxis::Row, rtl);
    // `normal` breaks a column rule at each gap between rows, and leaves a
    // row rule whole across the gaps between columns.
    if column_rules.rule_break == RuleBreak::Normal {
        column_rules.rule_break = RuleBreak::Intersection;
    }
    if row_rules.rule_break == RuleBreak::Normal {
        row_rules.rule_break = RuleBreak::None;
    }
    // The gaps of each row, the rows in order down their box and the boxes
    // in order.
    let mut gaps: Vec<_> = gaps.collect();
    gaps.sort_by(|a, b| {
        a.fragmentainer
            .cmp(&b.fragmentainer)
            .then(a.top.total_cmp(&b.top))
            .then(a.middle.total_cmp(&b.middle))
    });
    let mut rows: Vec<&[&crate::node::RowColumnGap]> = Vec::new();
    let mut rest = gaps.as_slice();
    while let Some(first) = rest.first() {
        let len = rest
            .iter()
            .take_while(|gap| {
                gap.fragmentainer == first.fragmentainer && (gap.top - first.top).abs() < SAME
            })
            .count();
        rows.push(&rest[..len]);
        rest = &rest[len..];
    }
    let mut row_gaps: Vec<(f32, usize)> = row_gaps.to_vec();
    row_gaps.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.total_cmp(&b.0)));
    // The gaps between rows are counted in the box of each fragmentainer.
    let mut row_gap_index = Vec::with_capacity(row_gaps.len());
    for run in row_gaps.chunk_by(|a, b| a.1 == b.1) {
        row_gap_index.extend((0..run.len()).map(|index| GapIndex::new(index, run.len(), false)));
    }
    // The row gap that lies between each row and the next row of its box.
    let mut joins: Vec<Option<usize>> = vec![None; rows.len()];
    let mut next_gap = 0;
    for (index, pair) in rows.windows(2).enumerate() {
        let (above, below) = (pair[0][0], pair[1][0]);
        if above.fragmentainer != below.fragmentainer {
            continue;
        }
        let end = above.top + above.length;
        while row_gaps
            .get(next_gap)
            .is_some_and(|&(center, fragmentainer)| {
                (fragmentainer, center) < (above.fragmentainer, end - SAME)
            })
        {
            next_gap += 1;
        }
        if row_gaps
            .get(next_gap)
            .is_some_and(|&(center, fragmentainer)| {
                fragmentainer == above.fragmentainer && center < below.top + SAME
            })
        {
            joins[index] = Some(next_gap);
        }
    }
    let mut out = Vec::new();
    // A gap between two columns runs down the rows that the gaps between
    // rows join, as long as each of them has a gap there.
    // The gaps still open below the last row, in order across it.
    let mut open: Vec<Gap> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let joined_above = index > 0 && joins[index - 1].is_some();
        let mut above = std::mem::take(&mut open).into_iter().peekable();
        for (position, gap) in row.iter().enumerate() {
            let piece = Piece {
                start: gap.top,
                end: gap.top + gap.length,
                covered: false,
                visible: multicol_gap_visible(values, gap.occupied),
                flanked_after: false,
                crossing_after: 0.0,
                crossed_after: false,
            };
            // Gaps above that this row does not go on end above it.
            while let Some(ended) = above.next_if(|open| open.center < gap.middle - SAME) {
                push_gap(&mut out, &ended, &column_rules, GapAxis::Column, true);
            }
            match above.next_if(|open| joined_above && (open.center - gap.middle).abs() < SAME) {
                Some(mut column_gap) => {
                    // The junction above this piece is the gap between rows
                    // that joins the rows.
                    let crossing = joins[index - 1]
                        .map_or(0.0, |join| row_rules.width_at(row_gap_index[join]));
                    if let Some(last) = column_gap.pieces.last_mut() {
                        last.crossing_after = crossing;
                        last.crossed_after = crossing > 0.0;
                    }
                    column_gap.pieces.push(piece);
                    open.push(column_gap);
                }
                None => open.push(Gap {
                    center: gap.middle,
                    pieces: vec![piece],
                    index: GapIndex::new(position, row.len(), rtl),
                }),
            }
        }
        for ended in above {
            push_gap(&mut out, &ended, &column_rules, GapAxis::Column, true);
        }
        if joins[index].is_none() {
            for column_gap in open.drain(..) {
                push_gap(&mut out, &column_gap, &column_rules, GapAxis::Column, true);
            }
        }
    }
    // A gap between rows crosses the gaps between the columns of the rows on
    // either side; it spans the whole gap, so `*-rule-visibility-items`
    // leaves its pieces alone.
    let mut joined = vec![false; row_gaps.len()];
    for (index, join) in joins.iter().enumerate() {
        let Some(join) = *join else { continue };
        joined[join] = true;
        let mut columns: Vec<(f32, f32)> = rows[index]
            .iter()
            .chain(rows[index + 1].iter())
            .flat_map(|gap| gap.columns)
            .collect();
        columns.sort_by(|a, b| a.0.total_cmp(&b.0));
        columns.dedup_by(|a, b| (a.0 - b.0).abs() < SAME);
        // The gaps between columns on either side that meet this gap, each
        // with the used width of its rule.
        let crossings: Vec<(f32, f32)> = [rows[index], rows[index + 1]]
            .into_iter()
            .flat_map(|row| {
                row.iter().enumerate().map(|(position, gap)| {
                    let gap_index = GapIndex::new(position, row.len(), rtl);
                    // Only a gap whose rule paints next to the junction
                    // meets this one there.
                    let painted = multicol_gap_visible(values, gap.occupied);
                    (
                        gap.middle,
                        if painted {
                            column_rules.width_at(gap_index)
                        } else {
                            0.0
                        },
                    )
                })
            })
            .collect();
        push_row_gap(
            &mut out,
            (row_gaps[join].0, row_gap_index[join]),
            &columns,
            &crossings,
            inline,
            &row_rules,
        );
    }
    // Rows of a single column have no gaps of their own to find.
    for (index, (&(center, _), _)) in row_gaps
        .iter()
        .zip(&joined)
        .enumerate()
        .filter(|(_, (_, joined))| !**joined)
    {
        push_row_gap(
            &mut out,
            (center, row_gap_index[index]),
            &[],
            &[],
            inline,
            &row_rules,
        );
    }
    out
}

/// Push the row rules of the gap between two rows of columns centered at
/// `center`, crossing the gaps between `columns`, or spanning `inline`
/// where it crosses none.
fn push_row_gap(
    out: &mut Vec<GapRuleRect>,
    (center, index): (f32, GapIndex),
    columns: &[(f32, f32)],
    crossings: &[(f32, f32)],
    inline: (f32, f32),
    rules: &AxisRules,
) {
    const SAME: f32 = 0.01;
    let extents = if columns.is_empty() {
        std::slice::from_ref(&inline)
    } else {
        columns
    };
    let row_gap = Gap {
        center,
        pieces: extents
            .iter()
            .enumerate()
            .map(|(position, &(start, end))| {
                // The gaps between columns of the rows on either side abut
                // this gap rather than cross it, so `overlap-join` takes
                // this rule only to the middle of a junction, where it meets
                // its continuation; a junction joins when any of their rules
                // paints.
                let next = extents.get(position + 1).map_or(end, |next| next.0);
                let crossed_after = crossings.iter().any(|&(middle, width)| {
                    middle > end - SAME && middle < next + SAME && width > 0.0
                });
                Piece {
                    start,
                    end,
                    covered: false,
                    visible: true,
                    flanked_after: false,
                    crossing_after: 0.0,
                    crossed_after,
                }
            })
            .collect(),
        index,
    };
    push_gap(out, &row_gap, rules, GapAxis::Row, false);
}

/// The extent of a column rule of a multicolumn container that runs `extent`
/// from one content edge to the other, after its edge insets, or `None` when
/// they leave nothing of it.
pub(crate) fn column_rule_extent(
    values: &ComputedValues,
    extent: (f32, f32),
) -> Option<(f32, f32)> {
    let rules = axis_rules(values, GapAxis::Column, false);
    inset_range(extent, None, None, &rules)
}

/// Order the rules so that the axis `rule-overlap` puts on top paints last.
pub(crate) fn order(values: &ComputedValues, mut rules: Vec<GapRuleRect>) -> Vec<GapRuleRect> {
    let top = match values.gap_rules.overlap {
        RuleOverlap::ColumnOverRow => GapAxis::Column,
        _ => GapAxis::Row,
    };
    rules.sort_by_key(|rule| rule.axis == top);
    rules
}

/// The rule rectangles of a container laid out as `layout`, relative to its
/// border box, which is `width` wide, for its computed `values`.
pub(crate) fn rules(layout: &GapLayout, values: &ComputedValues, width: f32) -> Vec<GapRuleRect> {
    let mut out = Vec::new();
    match layout {
        GapLayout::Grid {
            columns,
            rows,
            items,
            rtl,
            vertical: None,
        } => grid_rules(
            &mut out,
            (columns, rows),
            items,
            values,
            GapAxis::Column,
            (false, *rtl),
        ),
        GapLayout::Grid {
            columns,
            rows,
            items,
            rtl,
            vertical: Some(right_to_left),
        } => {
            // On vertical axes the rows stack along the physical x axis,
            // from the right in `vertical-rl`, and the columns run down it.
            let count = rows.len();
            let mut xs: Vec<_> = rows
                .iter()
                .map(|&(start, end)| {
                    if *right_to_left {
                        (width - end, width - start)
                    } else {
                        (start, end)
                    }
                })
                .collect();
            if *right_to_left {
                xs.reverse();
            }
            let items: Vec<_> = items
                .iter()
                .map(|item| GridItemTracks {
                    columns: if *right_to_left {
                        (
                            count - item.rows.1.min(count),
                            count - item.rows.0.min(count),
                        )
                    } else {
                        item.rows
                    },
                    rows: item.columns,
                })
                .collect();
            grid_rules(
                &mut out,
                (&xs, columns),
                &items,
                values,
                GapAxis::Row,
                (*rtl, *right_to_left),
            );
        }
        GapLayout::Flex {
            lines,
            main,
            horizontal,
            row,
            main_reversed,
            cross_reversed,
        } => flex_rules(
            &mut out,
            lines,
            *main,
            (*horizontal, *row),
            *main_reversed,
            *cross_reversed,
            values,
        ),
    }
    order(values, out)
}

/// Whether a column rule of a multicol container with computed `values`
/// shows in a gap whose columns hold content `before` and `after` it;
/// `normal` behaves as `between` there (CSS Gaps 1 section 3.4).
pub(crate) fn multicol_gap_visible(values: &ComputedValues, (before, after): (bool, bool)) -> bool {
    match values.gap_rules.column_visibility {
        RuleVisibilityItems::Normal => before && after,
        visibility => visible(visibility, before, after),
    }
}

fn visible(visibility: RuleVisibilityItems, before: bool, after: bool) -> bool {
    match visibility {
        RuleVisibilityItems::Around => before || after,
        RuleVisibilityItems::Between => before && after,
        _ => true,
    }
}

/// The gaps between consecutive `tracks` in one axis of a grid, crossed by
/// the `cross` tracks of the other axis, each in the place of the gutter it
/// lies in and `None` for a collapsed one; `along` gives, for an item, its
/// tracks in the axis of `tracks`, and `across` those in the axis of `cross`.
fn grid_axis_gaps(
    tracks: &[(f32, f32)],
    cross: &[(f32, f32)],
    items: &[GridItemTracks],
    along: impl Fn(&GridItemTracks) -> (usize, usize),
    across: impl Fn(&GridItemTracks) -> (usize, usize),
    visibility: RuleVisibilityItems,
    (numbers, crossing): (&[Option<GapIndex>], &[f32]),
) -> Vec<Option<Gap>> {
    let (count, cross_count) = (tracks.len(), cross.len());
    let spans = || items.iter().map(|item| (along(item), across(item)));
    // Each item is charged once to each table, so the cost grows with the
    // items plus the cells rather than with their product.
    let occupied = marked_cells(count, cross_count, spans());
    // The gap after track `g` is covered where an item spans both sides.
    let covered = marked_cells(
        count,
        cross_count,
        spans().map(|((a0, a1), c)| ((a0, a1.saturating_sub(1)), c)),
    );
    // Items that end at track `g` (or start at track `g + 1`) and span the
    // junction after cross track `i`.
    let ends = marked_cells(
        count,
        cross_count,
        spans().map(|((_, a1), (c0, c1))| ((a1.saturating_sub(1), a1), (c0, c1.saturating_sub(1)))),
    );
    let starts = marked_cells(
        count,
        cross_count,
        spans()
            .filter(|&((a0, _), _)| a0 > 0)
            .map(|((a0, _), (c0, c1))| ((a0 - 1, a0), (c0, c1.saturating_sub(1)))),
    );
    let cell = |table: &[bool], track: usize, index: usize| table[track * cross_count + index];
    tracks
        .windows(2)
        .enumerate()
        .map(|(gap, pair)| {
            let number = numbers[gap]?;
            let center = (pair[0].1 + pair[1].0) / 2.0;
            let pieces = cross
                .iter()
                .enumerate()
                .map(|(index, &(start, end))| Piece {
                    start,
                    end,
                    covered: cell(&covered, gap, index),
                    visible: visible(
                        visibility,
                        cell(&occupied, gap, index),
                        cell(&occupied, gap + 1, index),
                    ),
                    // Items on both sides span the junction after this piece.
                    flanked_after: cell(&ends, gap, index) && cell(&starts, gap, index),
                    crossing_after: crossing.get(index).copied().unwrap_or(0.0),
                    // Filled in by `mark_crossed` once the crossing gaps
                    // are known.
                    crossed_after: false,
                })
                .collect();
            Some(Gap {
                center,
                pieces,
                index: number,
            })
        })
        .collect()
}

/// Mark the junctions of `gaps` that a painted segment of the crossing
/// gaps touches, where the gap after track `g` of `gaps` meets the crossing
/// gap `i` between pieces `g` and `g + 1` of that gap.
fn mark_crossed(
    gaps: &mut [Option<Gap>],
    crossing: &[Option<Gap>],
    (widths, rule_break): (&[f32], RuleBreak),
) {
    for (track, gap) in gaps.iter_mut().enumerate() {
        let Some(gap) = gap else { continue };
        for (index, piece) in gap.pieces.iter_mut().enumerate() {
            piece.crossed_after = widths.get(index).is_some_and(|&width| width > 0.0)
                && crossing
                    .get(index)
                    .and_then(Option::as_ref)
                    .is_some_and(|cross| {
                        cross.pieces[track..=track + 1]
                            .iter()
                            .any(|piece| piece.painted(rule_break))
                    });
        }
    }
}

/// Whether a track list holds a `repeat(auto-fit, ...)`, whose empty tracks
/// collapse.
fn auto_fits(template: &raikiri_style::ComputedGridTemplateTracks) -> bool {
    use raikiri_style::{ComputedGridTemplateTracks, ComputedGridTrackListComponent};
    match template {
        ComputedGridTemplateTracks::List(list) => list.components.iter().any(|component| {
            matches!(component, ComputedGridTrackListComponent::Repeat(repeat)
                if repeat.count == raikiri_style::property::GridRepeatCount::AutoFit)
        }),
        ComputedGridTemplateTracks::None => false,
    }
}

/// Which gap of their axis the gutters between consecutive `tracks` are,
/// numbered in order or from the last when `reversed`; `None` for a gutter
/// that collapses and decorates nothing, which only the tracks of an
/// `auto-fit` repeater (`collapsing`) can do.
fn gap_numbers(tracks: &[(f32, f32)], collapsing: bool, reversed: bool) -> Vec<Option<GapIndex>> {
    // The gutters of a collapsed `auto-fit` track collapse with it and
    // decorate nothing (CSS Grid 2 section 7.2.3.2). A used gap is never
    // narrower than the `gap` property, so where any gutter is open, an
    // empty one is collapsed; where none is, those beside an empty track are.
    const EMPTY: f32 = 0.01;
    let width = |pair: &[(f32, f32)]| pair[1].0 - pair[0].1;
    let open = tracks.windows(2).any(|pair| width(pair) > EMPTY);
    let collapsed = |pair: &[(f32, f32)]| {
        if !collapsing {
            false
        } else if open {
            width(pair) <= EMPTY
        } else {
            pair.iter().any(|&(start, end)| end - start <= EMPTY)
        }
    };
    let count = tracks.windows(2).filter(|pair| !collapsed(pair)).count();
    let mut next = 0;
    tracks
        .windows(2)
        .map(|pair| {
            (!collapsed(pair)).then(|| {
                next += 1;
                GapIndex::new(next - 1, count, reversed)
            })
        })
        .collect()
}

/// A `rows` by `columns` table of whether any of the half-open `areas`
/// (row range, column range) holds the cell; areas are clipped to the table.
fn marked_cells(
    rows: usize,
    columns: usize,
    areas: impl Iterator<Item = ((usize, usize), (usize, usize))>,
) -> Vec<bool> {
    // A two-dimensional difference table, summed up afterwards.
    let width = columns + 1;
    let mut diff = vec![0i32; (rows + 1) * width];
    for ((r0, r1), (c0, c1)) in areas {
        let (r1, c1) = (r1.min(rows), c1.min(columns));
        if r0 >= r1 || c0 >= c1 {
            continue;
        }
        diff[r0 * width + c0] += 1;
        diff[r0 * width + c1] -= 1;
        diff[r1 * width + c0] -= 1;
        diff[r1 * width + c1] += 1;
    }
    for row in 0..=rows {
        for column in 1..width {
            diff[row * width + column] += diff[row * width + column - 1];
        }
    }
    for row in 1..=rows {
        for column in 0..width {
            diff[row * width + column] += diff[(row - 1) * width + column];
        }
    }
    (0..rows)
        .flat_map(|row| (0..columns).map(move |column| (row, column)))
        .map(|(row, column)| diff[row * width + column] > 0)
        .collect()
}

/// The extents of the tracks of a grid along one physical axis.
type Tracks<'a> = &'a [(f32, f32)];

fn grid_rules(
    out: &mut Vec<GapRuleRect>,
    (xs, ys): (Tracks<'_>, Tracks<'_>),
    items: &[GridItemTracks],
    values: &ComputedValues,
    x_axis: GapAxis,
    (x_reversed, y_reversed): (bool, bool),
) {
    // The gaps between the tracks along the x axis hold rules of `x_axis`,
    // which run along y; `x_reversed` and `y_reversed` say whether the rules
    // in either set of gaps start at their high coordinate end.
    let y_axis = match x_axis {
        GapAxis::Column => GapAxis::Row,
        _ => GapAxis::Column,
    };
    let x_rules = axis_rules(values, x_axis, x_reversed);
    let y_rules = axis_rules(values, y_axis, y_reversed);
    let visibility = |axis| match axis {
        GapAxis::Column => values.gap_rules.column_visibility,
        _ => values.gap_rules.row_visibility,
    };
    let normal_is_all = |visibility| match visibility {
        RuleVisibilityItems::Normal => RuleVisibilityItems::All,
        other => other,
    };
    // The gaps along an axis are numbered in the direction the rules across
    // them start from.
    let (x_template, y_template) = match x_axis {
        GapAxis::Column => (&values.grid_template_columns, &values.grid_template_rows),
        _ => (&values.grid_template_rows, &values.grid_template_columns),
    };
    let x_numbers = gap_numbers(xs, auto_fits(x_template), y_reversed);
    let y_numbers = gap_numbers(ys, auto_fits(y_template), x_reversed);
    let crossing = |numbers: &[Option<GapIndex>], rules: &AxisRules| -> Vec<f32> {
        numbers
            .iter()
            .map(|number| number.map_or(0.0, |number| rules.width_at(number)))
            .collect()
    };
    let (x_crossing, y_crossing) = (
        crossing(&x_numbers, &x_rules),
        crossing(&y_numbers, &y_rules),
    );
    let mut x_gaps = grid_axis_gaps(
        xs,
        ys,
        items,
        |item| item.columns,
        |item| item.rows,
        normal_is_all(visibility(x_axis)),
        (&x_numbers, &y_crossing),
    );
    let mut y_gaps = grid_axis_gaps(
        ys,
        xs,
        items,
        |item| item.rows,
        |item| item.columns,
        normal_is_all(visibility(y_axis)),
        (&y_numbers, &x_crossing),
    );
    mark_crossed(&mut x_gaps, &y_gaps, (&y_crossing, y_rules.rule_break));
    mark_crossed(&mut y_gaps, &x_gaps, (&x_crossing, x_rules.rule_break));
    for gap in x_gaps.iter().flatten() {
        push_gap(out, gap, &x_rules, x_axis, true);
    }
    for gap in y_gaps.iter().flatten() {
        push_gap(out, gap, &y_rules, y_axis, false);
    }
}

fn flex_rules(
    out: &mut Vec<GapRuleRect>,
    lines: &[FlexLineGeometry],
    main: (f32, f32),
    (horizontal, row): (bool, bool),
    main_reversed: bool,
    cross_reversed: bool,
    values: &ComputedValues,
) {
    // The gaps between the items of a line run across the main axis; along
    // the inline axis they are column gaps.
    let (item_axis, line_axis) = if row {
        (GapAxis::Column, GapAxis::Row)
    } else {
        (GapAxis::Row, GapAxis::Column)
    };
    let mut item_rules = axis_rules(values, item_axis, cross_reversed);
    let mut line_rules = axis_rules(values, line_axis, main_reversed);
    // `normal` behaves as `none` in a flex container.
    for rules in [&mut item_rules, &mut line_rules] {
        if rules.rule_break == RuleBreak::Normal {
            rules.rule_break = RuleBreak::None;
        }
    }
    let cross = |line: &FlexLineGeometry| line.cross;
    let item_gaps = |line: &FlexLineGeometry| -> Vec<(f32, f32)> {
        line.items
            .windows(2)
            .map(|pair| (pair[0].1, pair[1].0))
            .filter(|(start, end)| end >= start)
            .collect()
    };
    // The gaps between items are numbered across the lines, which follow
    // each other in placement order, without starting again on each line
    // (CSS Gaps 1 section 4.6). Each gap keeps the used width of its rule.
    let line_gaps = lines.len().saturating_sub(1);
    let line_index = |position: usize| GapIndex::new(position, line_gaps, cross_reversed);
    let mut item_gap_lists: Vec<Vec<(f32, f32)>> = lines.iter().map(item_gaps).collect();
    let total: usize = item_gap_lists.iter().map(Vec::len).sum();
    let mut first = vec![0; lines.len()];
    let mut next = 0;
    let placement: Vec<usize> = if cross_reversed {
        (0..lines.len()).rev().collect()
    } else {
        (0..lines.len()).collect()
    };
    for &line in &placement {
        first[line] = next;
        next += item_gap_lists[line].len();
    }
    let numbered: Vec<Vec<(f32, f32, GapIndex, f32)>> = item_gap_lists
        .iter_mut()
        .enumerate()
        .map(|(line, gaps)| {
            let count = gaps.len();
            gaps.iter()
                .enumerate()
                .map(|(position, &(start, end))| {
                    let in_line = GapIndex::new(position, count, main_reversed).index;
                    let index = GapIndex::new(first[line] + in_line, total, false);
                    (start, end, index, item_rules.width_at(index))
                })
                .collect()
        })
        .collect();
    for (index, line) in lines.iter().enumerate() {
        // A gap between items spans its line; the line's edges are junctions
        // with the gaps between lines, except at the ends of the container.
        let (start, end) = cross(line);
        let before = (index > 0).then(|| {
            Crossing::painted(
                start - cross(&lines[index - 1]).1,
                line_rules.width_at(line_index(index - 1)),
            )
        });
        let after = lines.get(index + 1).map(|next| {
            Crossing::painted(cross(next).0 - end, line_rules.width_at(line_index(index)))
        });
        for &(gap_start, gap_end, gap_index, _) in &numbered[index] {
            let gap = Gap {
                center: (gap_start + gap_end) / 2.0,
                pieces: vec![Piece {
                    start,
                    end,
                    covered: false,
                    visible: true,
                    flanked_after: false,
                    crossing_after: 0.0,
                    crossed_after: false,
                }],
                index: gap_index,
            };
            push_segment(out, &gap, &item_rules, item_axis, horizontal, before, after);
        }
    }
    for (position, pair) in numbered.windows(2).enumerate() {
        let center = (cross(&lines[position]).1 + cross(&lines[position + 1]).0) / 2.0;
        // The junctions are where gaps between items of either line meet
        // this gap; overlapping ones join. Those gaps abut this one rather
        // than cross it, so `overlap-join` takes this rule only to the
        // middle of a junction, where it meets its continuation; a junction
        // joins when any of their rules paints.
        let mut junctions: Vec<(f32, f32, f32)> = pair
            .iter()
            .flatten()
            .map(|&(start, end, _, width)| (start, end, width))
            .collect();
        junctions.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<(f32, f32, f32)> = Vec::new();
        for (start, end, width) in junctions {
            match merged.last_mut() {
                Some(last) if start <= last.1 => {
                    last.1 = last.1.max(end);
                    last.2 = last.2.max(width);
                }
                _ => merged.push((start, end, width)),
            }
        }
        let mut pieces = Vec::new();
        let mut cursor = main.0;
        for (start, end, width) in merged {
            pieces.push(Piece {
                start: cursor,
                end: start,
                covered: false,
                visible: true,
                flanked_after: false,
                crossing_after: 0.0,
                crossed_after: width > 0.0,
            });
            cursor = end;
        }
        pieces.push(Piece {
            start: cursor,
            end: main.1,
            covered: false,
            visible: true,
            flanked_after: false,
            crossing_after: 0.0,
            crossed_after: false,
        });
        let gap = Gap {
            center,
            pieces,
            index: line_index(position),
        };
        push_gap(out, &gap, &line_rules, line_axis, !horizontal);
    }
}

#[cfg(test)]
mod tests;
