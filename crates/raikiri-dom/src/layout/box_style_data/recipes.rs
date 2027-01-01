use raikiri_layout_style::StyleMetadata;
use raikiri_layout_style::values::{Direction as LayoutDirection, Display};
use raikiri_style::property::{
    BorderCollapseValue, CaptionSideValue, Direction, DisplayValue, OverflowValue,
};
use raikiri_style::{
    ComputedBorderSpacing, ComputedFlexBasis as FlexBasis, ComputedLengthPercentageOrAuto as L,
    ComputedValues,
};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum RecipeKind {
    InitialContainingBlock {
        width: f32,
        height: f32,
    },
    AnonymousTable {
        owner: usize,
    },
    AnonymousCell {
        owner: usize,
    },
    /// The block around the contents of `owner`, a flex or grid `details`,
    /// other than its summary.
    DetailsContent {
        owner: usize,
    },
    /// The flex or grid item of the `::before` or `::after` of `owner`.
    GeneratedItem {
        owner: usize,
        pseudo: raikiri_style::PseudoElem,
    },
    Contents,
    Spanner,
    NeutralSource,
}

#[derive(Clone, Copy)]
pub(crate) struct BoxFacts {
    pub(crate) direction: LayoutDirection,
    pub(crate) metadata: StyleMetadata,
}

impl BoxFacts {
    pub(crate) fn for_node(node: &crate::node::Node, direction: LayoutDirection) -> Self {
        let mut flags = if node.layout_display() == Display::Block {
            raikiri_layout_style::StyleFlags::BLOCK
        } else {
            raikiri_layout_style::StyleFlags::EMPTY
        };
        if node.layout_display() == Display::None {
            flags = flags.union(raikiri_layout_style::StyleFlags::HIDDEN);
        }
        Self {
            direction,
            metadata: crate::layout::style_views::metadata::node_metadata(node, flags),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TableFacts {
    pub(crate) owner: usize,
    pub(crate) box_facts: BoxFacts,
    pub(crate) border_collapse: BorderCollapseValue,
    pub(crate) border_spacing: ComputedBorderSpacing,
    pub(crate) caption_side: CaptionSideValue,
}

impl TableFacts {
    pub(crate) fn from_owner(
        document: &crate::Document,
        cascade: &raikiri_style::CascadeResult,
        key: usize,
        owner: usize,
    ) -> Self {
        let source = &cascade.computed[owner];
        let direction = crate::layout::bridge::direction_for_axes(
            &cascade.computed[owner],
            crate::layout::bridge::uses_vertical_axes(cascade, owner),
        );
        let mut box_facts = BoxFacts::for_node(&document.nodes[key], direction);
        box_facts.metadata.used_writing_mode = document.nodes[owner].used_writing_mode;
        Self {
            owner,
            box_facts,
            border_collapse: source.border_collapse,
            border_spacing: source.border_spacing,
            caption_side: source.caption_side,
        }
    }
}

pub(crate) struct Recipe {
    pub(crate) kind: RecipeKind,
    pub(crate) values: Arc<ComputedValues>,
    pub(crate) metadata: StyleMetadata,
}

pub(crate) fn neutral_initial_values() -> ComputedValues {
    static EMPTY_TRACKS: OnceLock<Arc<Vec<raikiri_style::ComputedGridTrackSize>>> = OnceLock::new();
    let mut values = ComputedValues::initial();
    values.box_sizing = raikiri_style::property::BoxSizing::BorderBox;
    let empty = EMPTY_TRACKS.get_or_init(|| Arc::new(Vec::new()));
    values.grid_auto_columns = empty.clone();
    values.grid_auto_rows = empty.clone();
    values
}

pub(crate) fn empty_prepared_data() -> Arc<raikiri_layout_style::PreparedData> {
    static DATA: OnceLock<Arc<raikiri_layout_style::PreparedData>> = OnceLock::new();
    DATA.get_or_init(|| {
        Arc::new(
            raikiri_layout_style::PreparedData::prepare_with(
                &neutral_initial_values(),
                // cov:ignore: neutral CSS-initial values have no calc slots, so this factory cannot run.
                |_, _, _| unreachable!("neutral initial properties have no calc slots"),
            )
            .expect("neutral initial properties have valid calc payloads"),
        )
    })
    .clone()
}

fn values(facts: BoxFacts, display: DisplayValue) -> ComputedValues {
    let mut values = neutral_initial_values();
    values.display = display;
    values.direction = match facts.direction {
        LayoutDirection::Ltr => Direction::Ltr,
        LayoutDirection::Rtl => Direction::Rtl,
    };
    values
}

pub(crate) fn initial_containing_block(width: f32, height: f32, facts: BoxFacts) -> Recipe {
    let mut values = values(facts, DisplayValue::Block);
    values.width = L::Px(width);
    values.height = L::Px(height);
    Recipe {
        kind: RecipeKind::InitialContainingBlock { width, height },
        values: Arc::new(values),
        metadata: facts.metadata,
    }
}

fn table(kind: RecipeKind, display: DisplayValue, facts: TableFacts) -> Recipe {
    let mut values = values(facts.box_facts, display);
    values.border_collapse = facts.border_collapse;
    values.border_spacing = facts.border_spacing;
    values.caption_side = facts.caption_side;
    Recipe {
        kind,
        values: Arc::new(values),
        metadata: facts.box_facts.metadata,
    }
}

pub(crate) fn anonymous_table(facts: TableFacts) -> Recipe {
    table(
        RecipeKind::AnonymousTable { owner: facts.owner },
        DisplayValue::Table,
        facts,
    )
}

pub(crate) fn anonymous_cell(facts: TableFacts) -> Recipe {
    table(
        RecipeKind::AnonymousCell { owner: facts.owner },
        DisplayValue::TableCell,
        facts,
    )
}

/// The block around the contents of `facts.owner`, a flex or grid
/// `details`, other than its summary: a block with initial values but for
/// the inherited table properties every anonymous box of `owner` copies.
pub(crate) fn details_content(facts: TableFacts) -> Recipe {
    table(
        RecipeKind::DetailsContent { owner: facts.owner },
        DisplayValue::Block,
        facts,
    )
}

/// The flex or grid item of the `pseudo` of `facts.owner`: a block with the
/// properties that place an item, the margins and the border-box sizes (see
/// [`item_sizes`]), from the pseudo-element's style `cv`. Its other
/// properties go to the block-level box in its paragraph, which fills it.
/// `container` is the style of the flex or grid container, whose main axis
/// the item's `flex-basis` is measured along.
pub(crate) fn generated_item(
    facts: TableFacts,
    pseudo: raikiri_style::PseudoElem,
    cv: &ComputedValues,
    container: &ComputedValues,
) -> Recipe {
    // An in-flow pseudo-element of a box that is no flex or grid container
    // and does not float has its layout-only box as an atomic inline. An
    // absolutely positioned box is blockified (CSS 2.1 §9.7).
    let atomic = !container.display.is_flex_or_grid_container()
        && cv.float == raikiri_style::property::FloatValue::None
        && !is_out_of_flow(cv);
    let display = if atomic {
        DisplayValue::InlineBlock
    } else {
        DisplayValue::Block
    };
    let mut values = values(facts.box_facts, display);
    copy_generated_box_properties(&mut values, cv, container);
    Recipe {
        kind: RecipeKind::GeneratedItem {
            owner: facts.owner,
            pseudo,
        },
        values: Arc::new(values),
        metadata: facts.box_facts.metadata,
    }
}

/// Copy the properties that place the box of a `::before` or `::after` among
/// the children of `container`: those of a flex or grid item, or of a float
/// in a block container.
fn copy_generated_box_properties(
    values: &mut ComputedValues,
    cv: &ComputedValues,
    container: &ComputedValues,
) {
    if is_out_of_flow(cv) {
        copy_out_of_flow_properties(values, cv, container);
    } else if container.display.is_flex_or_grid_container() {
        copy_item_properties(values, cv, container);
    } else {
        copy_float_properties(values, cv, container);
    }
}

/// Whether the box styled by `cv` is absolutely positioned or fixed.
fn is_out_of_flow(cv: &ComputedValues) -> bool {
    matches!(
        cv.position,
        raikiri_style::property::PositionValue::Absolute
            | raikiri_style::property::PositionValue::Fixed
    )
}

/// Copy the properties that place an absolutely positioned or fixed
/// `::before` or `::after` against its containing block: the box is
/// positioned, offset and stacked as the pseudo-element is, with its margins
/// and border-box sizes (CSS 2.1 §9.3.2, §10.3.7, §10.6.4), its alignment
/// and grid placement where its containing block is a grid (CSS Grid 1
/// §9.1, CSS Box Alignment 3 §5.4), and the block-level box it holds fills
/// it.
fn copy_out_of_flow_properties(
    values: &mut ComputedValues,
    cv: &ComputedValues,
    container: &ComputedValues,
) {
    copy_float_properties(values, cv, container);
    // `float` computes to `none`, and `clear` applies to in-flow boxes only.
    values.float = raikiri_style::property::FloatValue::None;
    values.clear = raikiri_style::property::ClearValue::None;
    values.position = cv.position.clone();
    values.top = cv.top.clone();
    values.right = cv.right.clone();
    values.bottom = cv.bottom.clone();
    values.left = cv.left.clone();
    values.z_index = cv.z_index;
    values.align_self = cv.align_self;
    values.justify_self = cv.justify_self;
    values.grid_row_start = cv.grid_row_start.clone();
    values.grid_row_end = cv.grid_row_end.clone();
    values.grid_column_start = cv.grid_column_start.clone();
    values.grid_column_end = cv.grid_column_end.clone();
}

/// Copy the properties that place a floated `::before` or `::after` of a
/// block container among the container's children: the box floats and
/// clears as the pseudo-element does, with its margins and border-box sizes
/// (CSS 2.1 §9.5), and the block-level box it holds fills it.
fn copy_float_properties(
    values: &mut ComputedValues,
    cv: &ComputedValues,
    container: &ComputedValues,
) {
    let percent_padding = takes_percent_padding(cv, container.cssom_writing_mode.is_vertical());
    values.float = cv.float;
    values.clear = cv.clear;
    values.margin = cv.margin.clone();
    values.box_sizing = raikiri_style::property::BoxSizing::BorderBox;
    let neutral = neutral_initial_values();
    let [width, min_width, max_width, height, min_height, max_height] =
        item_sizes(cv, percent_padding, Item::Float);
    values.width = width.unwrap_or(neutral.width);
    values.min_width = min_width.unwrap_or(neutral.min_width);
    values.max_width = max_width.unwrap_or(neutral.max_width);
    values.height = height.unwrap_or(neutral.height);
    values.min_height = min_height.unwrap_or(neutral.min_height);
    values.max_height = max_height.unwrap_or(neutral.max_height);
    item_aspect_ratio(values, cv, None);
    if cv.float == raikiri_style::property::FloatValue::None {
        // The atomic inline of an `inline-block` pseudo-element sits on the
        // line as the pseudo-element does, and an overflow other than
        // `visible` puts its baseline at its bottom margin edge (CSS 2.1
        // §10.8.1).
        values.vertical_align = cv.vertical_align;
        values.overflow = cv.overflow;
    }
}

/// Copy the properties that place a flex or grid item in its container.
///
/// A `display: contents` pseudo-element has no box, so its contents form an
/// anonymous item that keeps the initial values.
fn copy_item_properties(
    values: &mut ComputedValues,
    cv: &ComputedValues,
    container: &ComputedValues,
) {
    if cv.display == DisplayValue::Contents {
        return;
    }
    let percent_padding = takes_percent_padding(cv, container.cssom_writing_mode.is_vertical());
    values.order = cv.order;
    values.flex_grow = cv.flex_grow;
    values.flex_shrink = cv.flex_shrink;
    values.align_self = cv.align_self;
    values.justify_self = cv.justify_self;
    values.grid_row_start = cv.grid_row_start.clone();
    values.grid_row_end = cv.grid_row_end.clone();
    values.grid_column_start = cv.grid_column_start.clone();
    values.grid_column_end = cv.grid_column_end.clone();
    values.margin = cv.margin.clone();
    values.box_sizing = raikiri_style::property::BoxSizing::BorderBox;
    let [width, min_width, max_width, height, min_height, max_height] = item_sizes(
        cv,
        percent_padding,
        if container.display.is_flex_container() {
            Item::Flex
        } else {
            Item::Grid
        },
    );
    // A row runs along the container's inline axis, a column across it.
    let row = matches!(
        container.flex_direction,
        raikiri_style::property::FlexDirectionValue::Row
            | raikiri_style::property::FlexDirectionValue::RowReverse
    );
    let main_horizontal = row != container.cssom_writing_mode.is_vertical();
    let main_edges = item_edges(cv, percent_padding)[usize::from(!main_horizontal)];
    values.flex_basis =
        item_flex_basis(cv, main_edges).unwrap_or(neutral_initial_values().flex_basis);
    let neutral = neutral_initial_values();
    values.width = width.unwrap_or(neutral.width);
    values.min_width = min_width.unwrap_or(neutral.min_width);
    values.max_width = max_width.unwrap_or(neutral.max_width);
    values.height = height.unwrap_or(neutral.height);
    values.min_height = min_height.unwrap_or(neutral.min_height);
    values.max_height = max_height.unwrap_or(neutral.max_height);
    // A `calc()` basis that may resolve below zero keeps its own zero clamp
    // the same way as a size (see `item_sizes`). The automatic minimum of an
    // item that is not a scroll container, its content, already holds the
    // edges (CSS Flexbox 1 §4.5).
    let (minimum, authored_minimum) = if main_horizontal {
        (&mut values.min_width, &cv.min_width)
    } else {
        (&mut values.min_height, &cv.min_height)
    };
    if let FlexBasis::Calc(basis) = cv.flex_basis
        && (basis.percent < 0.0 || basis.px < 0.0)
        && let Some(edges) = main_edges
        && edges != NO_EDGES
        && cv.box_sizing != raikiri_style::property::BoxSizing::BorderBox
        && matches!(authored_minimum, L::Auto)
        && scrolls(cv)
    {
        *minimum = edges_length(edges);
    }
    // A scroll container's automatic minimum size is zero (CSS Flexbox 1
    // §4.5), so the item clips its overflow like the box.
    values.overflow = cv.overflow;
    // A flex item that stretches across the line keeps an automatic cross
    // size; the size the ratio transfers only holds it open.
    let align = match cv.align_self {
        raikiri_style::property::AlignSelfValue::Value(align) => align,
        _ => container.align_items,
    };
    let stretched = container.display.is_flex_container()
        && matches!(
            align,
            raikiri_style::property::SelfAlignmentValue::Normal
                | raikiri_style::property::SelfAlignmentValue::Stretch
        );
    item_aspect_ratio(values, cv, stretched.then_some(main_horizontal));
}

/// The border-box sizes of the box styled by `cv`, for the item that stands
/// for it, as `[width, min-width, max-width, height, min-height,
/// max-height]`: each one that has a border-box value here, which the item
/// takes in place of the box. A length, a percentage, or `auto`, with
/// padding of lengths, has one; a size the box keeps resolves against the
/// item instead of the container. Where `percent_padding` holds, a
/// percentage of the horizontal padding is folded into the widths (see
/// [`takes_percent_padding`]); `item` tells what kind of item stands for
/// the box.
pub(crate) fn item_sizes(cv: &ComputedValues, percent_padding: bool, item: Item) -> [Option<L>; 6] {
    let edges = item_edges(cv, percent_padding);
    let border_box = cv.box_sizing == raikiri_style::property::BoxSizing::BorderBox;
    let size = |value: &L, edges: Option<Edges>| {
        // The content of the item is the box, so a content keyword sizes the
        // item to the box's border box.
        if matches!(
            value,
            L::Auto | L::MinContent | L::MaxContent | L::FitContent
        ) {
            return Some(value.clone());
        }
        let edges = if border_box { NO_EDGES } else { edges? };
        let calc = |percent, px| {
            if px == 0.0 {
                L::Percent(percent)
            } else {
                L::Calc(Edges { percent, px })
            }
        };
        match value {
            L::Px(px) if edges.percent == 0.0 => Some(L::Px(px + edges.px)),
            L::Px(px) => Some(calc(edges.percent, px + edges.px)),
            L::Percent(percent) => Some(calc(percent + edges.percent, edges.px)),
            L::Calc(value) => Some(L::Calc(Edges {
                percent: value.percent + edges.percent,
                px: value.px + edges.px,
            })),
            _ => None,
        }
    };
    let mut sizes = [
        size(&cv.width, edges[0]),
        size(&cv.min_width, edges[0]),
        size(&cv.max_width, edges[0]),
        size(&cv.height, edges[1]),
        size(&cv.min_height, edges[1]),
        size(&cv.max_height, edges[1]),
    ];
    // A `calc()` size that may resolve below zero is clamped at zero before
    // the padding and border are added (CSS Values 4 §10.12), which the sum
    // above loses: the edges stay a minimum of the item, where the box has
    // no minimum of its own. The automatic minimum of a flex or grid item
    // that is not a scroll container, its content, already holds the edges
    // (CSS Flexbox 1 §4.5, CSS Grid 1 §6.6), short of its width, which then
    // alone needs the floor.
    let content_minimum = item != Item::Float && !scrolls(cv);
    for (axis, sizes) in sizes.chunks_mut(3).enumerate() {
        let values = [
            [&cv.width, &cv.min_width, &cv.max_width],
            [&cv.height, &cv.min_height, &cv.max_height],
        ][axis];
        if let Some(edges) = edges[axis]
            && !border_box
            && edges != NO_EDGES
            && matches!(values[1], L::Auto)
            && values[..if content_minimum { 1 } else { 3 }]
                .iter()
                .any(|value| matches!(value, L::Calc(calc) if calc.percent < 0.0 || calc.px < 0.0))
        {
            sizes[1] = Some(edges_length(edges));
        }
    }
    // A percentage of the padding counts as zero while the container's size
    // is not known (CSS Sizing 3 §5.2.1), where the item's `calc()` width
    // would count as `auto`: the length and the rest of the edges stay a
    // floor of a float or grid item, which never shrinks below its width,
    // short of its `max-width`. A flex item may shrink below it, so it takes
    // no floor, nor does a box whose `max-width` is not a length.
    let maximum = match cv.max_width {
        L::Px(maximum) => Some(maximum),
        L::Auto => Some(f32::INFINITY),
        _ => None,
    };
    if let (L::Px(width), Some(maximum), Some(edges), Some(minimum)) =
        (&cv.width, maximum, edges[0], &mut sizes[1])
        && !border_box
        && item != Item::Flex
        && edges.percent != 0.0
    {
        raise_minimum(minimum, width.min(maximum) + edges.px);
    }
    sizes
}

/// Whether the item of a `::before` or `::after` styled by `cv` takes a
/// percentage of its horizontal padding into its width: where the padding
/// and the width resolve against the same size, the width of the container,
/// whose writing mode is vertical where `container_vertical` holds (CSS Box
/// 4 §3.2).
pub(crate) fn takes_percent_padding(cv: &ComputedValues, container_vertical: bool) -> bool {
    !cv.cssom_writing_mode.is_vertical() && !container_vertical
}

/// The padding and border of a box along one axis: a percentage of the
/// containing block's inline size plus a length.
type Edges = raikiri_style::property::CalcLengthPercentage;

/// No padding and border.
const NO_EDGES: Edges = Edges {
    percent: 0.0,
    px: 0.0,
};

/// The horizontal and the vertical padding and border of the box styled by
/// `cv`, where the item can take them on: padding of lengths on either
/// axis, and a percentage of the padding on the axis whose sizes resolve
/// against the same inline size as the padding (CSS Box 4 §3.2), the
/// horizontal one in a horizontal writing mode.
fn item_edges(cv: &ComputedValues, percent_padding: bool) -> [Option<Edges>; 2] {
    use raikiri_style::{ComputedLengthPercentageOrCalc as P, ComputedPadding};
    let padding = |sides: [&ComputedPadding; 2], percent_allowed: bool| {
        sides.iter().try_fold(NO_EDGES, |sum, side| match side {
            ComputedPadding::Linear(P::Px(px)) => Some(Edges {
                px: sum.px + px,
                ..sum
            }),
            ComputedPadding::Linear(P::Percent(percent)) if percent_allowed => Some(Edges {
                percent: sum.percent + percent,
                ..sum
            }),
            // A side is clamped at zero on its own, which a sum of terms
            // that may fall below it would lose.
            ComputedPadding::Linear(P::Calc(calc))
                if percent_allowed && calc.percent >= 0.0 && calc.px >= 0.0 =>
            {
                Some(Edges {
                    percent: sum.percent + calc.percent,
                    px: sum.px + calc.px,
                })
            }
            _ => None,
        })
    };
    let border = &cv.border;
    let with_border = |edges: Edges, border: f32| Edges {
        px: edges.px + border,
        ..edges
    };
    [
        padding([&cv.padding.left, &cv.padding.right], percent_padding)
            .map(|edges| with_border(edges, border.left.width().px() + border.right.width().px())),
        padding([&cv.padding.top, &cv.padding.bottom], false)
            .map(|edges| with_border(edges, border.top.width().px() + border.bottom.width().px())),
    ]
}

/// The padding and border of `edges`, where they are lengths alone.
fn edges_px(edges: Option<Edges>) -> Option<f32> {
    edges
        .filter(|edges| edges.percent == 0.0)
        .map(|edges| edges.px)
}

/// The border-box `flex-basis` of the box styled by `cv`, whose padding and
/// border along the main axis are `edges`, where it has one (see
/// [`item_sizes`]).
fn item_flex_basis(cv: &ComputedValues, edges: Option<Edges>) -> Option<FlexBasis> {
    let border_box = cv.box_sizing == raikiri_style::property::BoxSizing::BorderBox;
    let edges = || if border_box { Some(NO_EDGES) } else { edges };
    let calc = |percent, px| match px {
        0.0 => FlexBasis::Percent(percent),
        px => FlexBasis::Calc(Edges { percent, px }),
    };
    Some(match cv.flex_basis {
        FlexBasis::Px(px) => match edges()? {
            edges if edges.percent == 0.0 => FlexBasis::Px(px + edges.px),
            edges => calc(edges.percent, px + edges.px),
        },
        FlexBasis::Percent(percent) => {
            let edges = edges()?;
            calc(percent + edges.percent, edges.px)
        }
        FlexBasis::Calc(value) => {
            let edges = edges()?;
            FlexBasis::Calc(Edges {
                percent: value.percent + edges.percent,
                px: value.px + edges.px,
            })
        }
        keyword => keyword,
    })
}

/// The kind of item that stands for a generated box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    /// A float, which never shrinks below its width.
    Float,
    /// A flex item, which may shrink below its width.
    Flex,
    /// A grid item.
    Grid,
}

/// Whether the box styled by `cv` is a scroll container, whose automatic
/// minimum size is zero.
fn scrolls(cv: &ComputedValues) -> bool {
    [cv.overflow.x, cv.overflow.y].iter().any(|overflow| {
        matches!(
            overflow,
            OverflowValue::Hidden | OverflowValue::Scroll | OverflowValue::Auto
        )
    })
}

/// The padding and border `edges` as a length.
fn edges_length(edges: Edges) -> L {
    if edges.percent == 0.0 {
        L::Px(edges.px)
    } else {
        L::Calc(edges)
    }
}

/// Raise the minimum size `minimum` to `size` px, unless it is a
/// percentage or a keyword the item resolves on its own.
fn raise_minimum(minimum: &mut L, size: f32) {
    let current = match minimum {
        L::Px(px) => *px,
        L::Auto => 0.0,
        _ => return,
    };
    *minimum = L::Px(current.max(size));
}

/// Give the item `values` the preferred aspect ratio of the box styled by
/// `cv` (CSS Box Sizing 4 §5.1): the ratio itself where the item's border
/// box is the box the ratio applies to, so that the other axis follows the
/// size the item flexes or stretches to; else the size the ratio transfers
/// to the other axis from a length on one axis, through the content box.
/// `stretched_across` says, for a flex item that stretches across its line,
/// whether the main axis is horizontal: the size transferred to the cross
/// axis is then a minimum.
fn item_aspect_ratio(
    values: &mut ComputedValues,
    cv: &ComputedValues,
    stretched_across: Option<bool>,
) -> Option<()> {
    let (width, height) = cv.aspect_ratio.ratio?;
    let ratio = Some(width / height).filter(|ratio| ratio.is_finite() && *ratio > 0.0)?;
    let border_box = cv.box_sizing == raikiri_style::property::BoxSizing::BorderBox;
    let edges = if border_box {
        [Some(0.0); 2]
    } else {
        item_edges(cv, false).map(edges_px)
    };
    let (horizontal, vertical) = (edges[0]?, edges[1]?);
    if horizontal == 0.0 && vertical == 0.0 {
        values.aspect_ratio = cv.aspect_ratio;
        return Some(());
    }
    if let (L::Px(width), L::Auto) = (&cv.width, &cv.height) {
        let height = width / ratio + vertical;
        match stretched_across {
            Some(true) => raise_minimum(&mut values.min_height, height),
            _ => values.height = L::Px(height),
        }
    } else if let (L::Auto, L::Px(height)) = (&cv.width, &cv.height) {
        let width = height * ratio + horizontal;
        match stretched_across {
            Some(false) => raise_minimum(&mut values.min_width, width),
            _ => values.width = L::Px(width),
        }
    }
    Some(())
}

/// Whether `values` hold the item or float properties of `cv`.
fn same_item_properties(
    values: &ComputedValues,
    cv: &ComputedValues,
    container: &ComputedValues,
) -> bool {
    let mut copy = values.clone();
    copy_generated_box_properties(&mut copy, cv, container);
    copy == *values
}

pub(crate) fn contents(facts: BoxFacts) -> Recipe {
    Recipe {
        kind: RecipeKind::Contents,
        values: Arc::new(values(facts, DisplayValue::Contents)),
        metadata: facts.metadata,
    }
}

pub(crate) fn spanner(facts: BoxFacts) -> Recipe {
    Recipe {
        kind: RecipeKind::Spanner,
        values: Arc::new(values(facts, DisplayValue::Contents)),
        metadata: facts.metadata,
    }
}

pub(crate) fn neutral_source(facts: BoxFacts) -> Recipe {
    static LTR: OnceLock<Arc<ComputedValues>> = OnceLock::new();
    static RTL: OnceLock<Arc<ComputedValues>> = OnceLock::new();
    let shared = match facts.direction {
        LayoutDirection::Ltr => &LTR,
        LayoutDirection::Rtl => &RTL,
    };
    Recipe {
        kind: RecipeKind::NeutralSource,
        values: shared
            .get_or_init(|| Arc::new(values(facts, DisplayValue::Inline)))
            .clone(),
        metadata: facts.metadata,
    }
}

pub(crate) fn refresh(
    document: &crate::Document,
    cascade: &raikiri_style::CascadeResult,
    key: crate::node::arena::BoxKey,
    index: usize,
    record: &super::BoxStyleData,
) -> Option<Recipe> {
    use crate::node::arena::BoxKey;
    let old_kind = record.recipe.expect("synthetic recipe has explicit inputs");
    let super::LayoutBase::Synthetic(values) = &record.base else {
        panic!("recipe input belongs to a synthetic base")
    };
    // The pseudo-element style a generated item is made from.
    let mut item_values = None;
    let (kind, facts, table_facts) = match old_kind {
        RecipeKind::InitialContainingBlock { .. } => {
            assert_eq!(key, BoxKey::InitialContainingBlock);
            (
                old_kind,
                crate::layout::initial_containing_block::recipe_facts(document, cascade),
                None,
            )
        }
        RecipeKind::AnonymousTable { owner } => {
            let BoxKey::AnonymousTable(slot) = key else {
                panic!("anonymous table identity")
            };
            let owner = document
                .table_objects
                .tables
                .get(slot)
                .map_or(owner, |table| table.parent);
            let facts = TableFacts::from_owner(document, cascade, index, owner);
            (
                RecipeKind::AnonymousTable { owner },
                facts.box_facts,
                Some(facts),
            )
        }
        RecipeKind::AnonymousCell { owner } | RecipeKind::DetailsContent { owner } => {
            let BoxKey::AnonymousCell(slot) = key else {
                panic!("anonymous cell identity")
            };
            let cell = document.table_objects.cells.get(slot);
            let owner = cell.map_or(owner, |cell| cell.owner);
            let details_content = cell.map_or(
                matches!(old_kind, RecipeKind::DetailsContent { .. }),
                |cell| cell.details_content,
            );
            let facts = TableFacts::from_owner(document, cascade, index, owner);
            let kind = if details_content {
                RecipeKind::DetailsContent { owner }
            } else {
                RecipeKind::AnonymousCell { owner }
            };
            (kind, facts.box_facts, Some(facts))
        }
        RecipeKind::GeneratedItem { owner, pseudo } => {
            let facts = TableFacts::from_owner(document, cascade, index, owner);
            // The float of a floated `::first-letter` takes the letter's
            // style as its paragraph resolved it, where it has one.
            let letter = document.floated_letter_values(index);
            // A pseudo-element that is gone leaves the item until the
            // layout-only boxes are built again.
            item_values = Some((
                facts,
                match letter {
                    Some(letter) => letter,
                    None => &**cascade
                        .pseudo
                        .get(&(raikiri_style::StyleNodeId::new(owner as u64), pseudo))?,
                },
                &cascade.computed[owner],
            ));
            (old_kind, facts.box_facts, None)
        }
        RecipeKind::Contents | RecipeKind::Spanner => {
            let BoxKey::Source(source) = key else {
                panic!("source wrapper identity")
            };
            let cv = &cascade.computed[source];
            // A lifted spanner wrapper is a block, or an inline box around
            // blocks, and the recipe is the same for both.
            let unchanged = if old_kind == RecipeKind::Contents {
                cv.display == DisplayValue::Contents
            } else {
                matches!(cv.display, DisplayValue::Block | DisplayValue::Inline)
            };
            assert!(
                unchanged,
                "changed wrapper identity requires source bridge: {:?}",
                cv.display
            );
            let direction = crate::layout::bridge::direction_for_axes(
                cv,
                crate::layout::bridge::uses_vertical_axes(cascade, source),
            );
            let mut facts = BoxFacts::for_node(&document.nodes[index], direction);
            if old_kind == RecipeKind::Contents {
                facts.metadata = crate::layout::style_views::metadata::node_metadata(
                    &document.nodes[index],
                    raikiri_layout_style::StyleFlags::EMPTY,
                );
            }
            (old_kind, facts, None)
        }
        RecipeKind::NeutralSource => {
            assert!(matches!(key, BoxKey::Source(_)));
            assert_ne!(
                document.nodes[index].kind(),
                raikiri_traits::NodeKind::Element,
                "changed source identity requires source bridge"
            );
            let facts = BoxFacts {
                direction: LayoutDirection::Ltr,
                metadata: crate::layout::style_views::metadata::node_metadata(
                    &document.nodes[index],
                    raikiri_layout_style::StyleFlags::EMPTY,
                ),
            };
            (old_kind, facts, None)
        }
    };
    let direction = match facts.direction {
        LayoutDirection::Ltr => Direction::Ltr,
        LayoutDirection::Rtl => Direction::Rtl,
    };
    let same_table = table_facts.is_none_or(|facts| {
        values.border_collapse == facts.border_collapse
            && values.border_spacing == facts.border_spacing
            && values.caption_side == facts.caption_side
    });
    let same_dimensions = match kind {
        RecipeKind::InitialContainingBlock { width, height } => {
            values.width == L::Px(width) && values.height == L::Px(height)
        }
        _ => true,
    };
    if old_kind == kind
        && item_values.is_none_or(|(_, cv, container)| same_item_properties(values, cv, container))
        && values.direction == direction
        && same_table
        && same_dimensions
        && record.metadata.flags == facts.metadata.flags
        && record.metadata.used_writing_mode == facts.metadata.used_writing_mode
        && record.metadata.claims == facts.metadata.claims
    {
        return None;
    }
    // Allocate a replacement only after current explicit inputs differ.
    Some(match kind {
        RecipeKind::InitialContainingBlock { width, height } => {
            initial_containing_block(width, height, facts)
        }
        RecipeKind::AnonymousTable { .. } => anonymous_table(table_facts.unwrap()),
        RecipeKind::AnonymousCell { .. } => anonymous_cell(table_facts.unwrap()),
        RecipeKind::DetailsContent { .. } => details_content(table_facts.unwrap()),
        RecipeKind::GeneratedItem { pseudo, .. } => {
            let (facts, cv, container) = item_values.unwrap();
            generated_item(facts, pseudo, cv, container)
        }
        RecipeKind::Contents => contents(facts),
        RecipeKind::Spanner => spanner(facts),
        RecipeKind::NeutralSource => neutral_source(facts),
    })
}

#[cfg(test)]
mod tests;
