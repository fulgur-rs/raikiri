use crate::overrides::OverrideKind;
use crate::values::{self, Dimension, LengthPercentage, LengthPercentageAuto};
use crate::*;
use raikiri_layout_geometry::{Edges, Point, Size};
use raikiri_style::{
    ComputedLengthPercentageOrAuto as L, ComputedLengthPercentageOrCalc as P,
    property::{
        BoxSizing, Contain, Direction, OverflowValue, PositionValue, TextOrientation, WritingMode,
    },
};

impl LayoutStyleView<'_> {
    /// Whether the box generates a layout box at all.
    #[inline]
    pub fn box_generation_mode(&self) -> values::BoxGenerationMode {
        if self.flags().contains(StyleFlags::HIDDEN) {
            values::BoxGenerationMode::None
        } else {
            values::BoxGenerationMode::Normal
        }
    }
    /// Whether the box lays out as a block-level box.
    #[inline]
    pub fn is_block(&self) -> bool {
        self.flags().contains(StyleFlags::BLOCK)
    }
    /// Whether the box is a replaced element whose automatic size may shrink.
    #[inline]
    pub fn is_compressible_replaced(&self) -> bool {
        self.flags().contains(StyleFlags::COMPRESSIBLE_REPLACED)
    }
    /// Whether the box is a replaced element.
    #[inline]
    pub fn is_replaced(&self) -> bool {
        self.flags().contains(StyleFlags::REPLACED)
    }
    /// Whether the box keeps its border box clear of the floats in its
    /// formatting context although it does not establish one.
    #[inline]
    pub fn avoids_floats(&self) -> bool {
        self.flags().contains(StyleFlags::AVOIDS_FLOATS)
    }
    /// The used box-sizing, including the border-box exception for side
    /// borders that [`sized_as_border_box`] describes.
    #[inline]
    pub fn box_sizing(&self) -> values::BoxSizing {
        let c = &*self.prepared.values;
        if matches!(c.box_sizing, BoxSizing::BorderBox)
            || (sized_as_border_box(c, self.is_replaced())
                && matches!(
                    self.base_length(LengthProperty::Width).value.as_ref(),
                    L::Auto
                ))
        {
            values::BoxSizing::BorderBox
        } else {
            values::BoxSizing::ContentBox
        }
    }
    /// Whether the line-left edge of the box is its inline end: its used
    /// `direction` is `rtl`, which upright vertical text forces to `ltr` (CSS
    /// Writing Modes 4 §5.1).
    #[inline]
    pub fn line_left_is_inline_end(&self) -> bool {
        let c = &*self.prepared.values;
        let upright = self.uses_vertical_direction()
            && c.text_orientation == TextOrientation::Upright
            && matches!(
                c.cssom_writing_mode,
                WritingMode::VerticalRl | WritingMode::VerticalLr
            );
        c.direction == Direction::Rtl && !upright
    }
    #[inline]
    pub(crate) fn uses_vertical_direction(&self) -> bool {
        self.vertical() || self.flags().contains(StyleFlags::SOURCE_VERTICAL_DIRECTION)
    }
    /// The used inline direction of the box.
    #[inline]
    pub fn direction(&self) -> values::Direction {
        let c = &*self.prepared.values;
        let vertical = self.uses_vertical_direction();
        let rtl = self.line_left_is_inline_end();
        let reversed = vertical && c.cssom_writing_mode == WritingMode::SidewaysLr;
        if rtl != reversed {
            values::Direction::Rtl
        } else {
            values::Direction::Ltr
        }
    }
    /// The used overflow of both axes, in the axes the view returns.
    #[inline]
    pub fn overflow(&self) -> Point<values::Overflow> {
        let get = |axis, base| {
            self.overrides()
                .find_map(|o| match o {
                    OverrideKind::Overflow(a, v) if a == axis => Some(v),
                    _ => None,
                })
                .unwrap_or(base)
        };
        let c = &*self.prepared.values;
        let (x, y) = (
            overflow(get(Axis::X, c.overflow.x)),
            overflow(get(Axis::Y, c.overflow.y)),
        );
        if self.geometry_transposed() {
            Point { x: y, y: x }
        } else {
            Point { x, y }
        }
    }
    /// The used position scheme.
    #[inline]
    pub fn position(&self) -> values::Position {
        match self.prepared.values.position {
            PositionValue::Absolute | PositionValue::Fixed => values::Position::Absolute,
            PositionValue::Relative => values::Position::Relative,
            PositionValue::Sticky => values::Position::Sticky,
            _ => values::Position::Static,
        }
    }
    /// Which kinds of absolutely positioned descendants this box contains.
    #[inline]
    pub fn is_containing_block(&self) -> values::ContainingBlockClaims {
        let positioning = values::ContainingBlockClaims {
            absolute: self.position().is_positioned(),
            fixed: false,
        };
        if self.use_prepared_claims && self.context.claims_policy == ClaimsPolicy::Prepared {
            self.prepared.metadata.claims.unwrap_or(positioning)
        } else {
            positioning
        }
    }
    /// The preferred size.
    #[inline]
    pub fn size(&self) -> Size<Dimension> {
        let mut size = self.size_axes(
            self.library_width(LengthProperty::Width).dimension(),
            self.library_height(LengthProperty::Height).dimension(),
        );
        if let Some(held) = self.context.held_cross_size
            && let Some(cross) = held.size
        {
            match held.axis {
                Axis::X => size.width = Dimension::length(cross),
                Axis::Y => size.height = Dimension::length(cross),
            }
        }
        size
    }
    /// The height from [`Self::size`] without reading an unused width
    /// in the common case. Keep axis projection and flex adjustments in
    /// the paired getters whenever they can affect the requested component.
    #[inline]
    pub fn height(&self) -> Dimension {
        if self.geometry_transposed() || self.context.held_cross_size.is_some() {
            return self.size().height;
        }
        self.library_height(LengthProperty::Height).dimension()
    }

    /// The height from [`Self::min_size`].
    #[inline]
    pub fn min_height(&self) -> LengthPercentageAuto {
        if self.geometry_transposed()
            || self.context.held_cross_size.is_some()
            || self.context.carried_min_height.is_some()
            || self.context.zero_min_main_axis.is_some()
            || self.flags().contains(StyleFlags::TABLE_CELL)
        {
            return self.min_size().height;
        }
        self.library_height(LengthProperty::MinHeight).auto(false)
    }

    /// The height from [`Self::max_size`].
    #[inline]
    pub fn max_height(&self) -> LengthPercentageAuto {
        if self.geometry_transposed()
            || self.context.held_cross_size.is_some()
            || self.context.unbounded_max[1]
        {
            return self.max_size().height;
        }
        self.library_height(LengthProperty::MaxHeight).auto(false)
    }

    /// The minimum size.
    #[inline]
    pub fn min_size(&self) -> Size<LengthPercentageAuto> {
        // CSS 2.1 section 10.7 leaves cell min-height undefined. Follow
        // Chromium: it does not floor the cell's content or its row height.
        let height = if self.flags().contains(StyleFlags::TABLE_CELL) {
            LengthPercentageAuto::auto()
        } else {
            self.library_height(LengthProperty::MinHeight).auto(false)
        };
        let min = self.size_axes(
            self.library_width(LengthProperty::MinWidth).auto(false),
            height,
        );
        let mut min = self.with_held_cross_size(min, |held| held.min);
        if let Some(width) = self.context.carried_min_width
            && min.width.is_auto()
        {
            min.width = LengthPercentageAuto::length(width);
        }
        if let Some(height) = self.context.carried_min_height
            && min.height.is_auto()
        {
            min.height = LengthPercentageAuto::length(height);
        }
        if let Some(floor) = self.context.ratio_edge_min_width
            && match min.width.expand() {
                values::ExpandedLengthPercentageAuto::Auto => true,
                values::ExpandedLengthPercentageAuto::Length(width) => width < floor,
                _ => false,
            }
        {
            min.width = LengthPercentageAuto::length(floor);
        }
        if let Some(axis) = self.context.zero_min_main_axis {
            let main = match axis {
                Axis::X => &mut min.width,
                Axis::Y => &mut min.height,
            };
            if main.is_auto() {
                *main = LengthPercentageAuto::length(0.0);
            }
        }
        if let Some(held) = self.context.held_cross_size
            && let Some(floor) = held.main_min
        {
            let main = match held.axis {
                Axis::X => &mut min.height,
                Axis::Y => &mut min.width,
            };
            if main.is_auto() {
                *main = LengthPercentageAuto::length(floor);
            }
        }
        min
    }
    /// The physical minimum height used by a vertical table's column sizing.
    ///
    /// Unlike [`Self::min_size`], this retains the cell's numeric minimum on
    /// the table's inline axis, including scoped overrides. The table resolves
    /// it without a percentage basis and accounts for box sizing.
    #[inline]
    pub fn vertical_table_cell_min_height(&self) -> LengthPercentageAuto {
        self.library_height(LengthProperty::MinHeight).auto(false)
    }
    /// The maximum size.
    #[inline]
    pub fn max_size(&self) -> Size<LengthPercentageAuto> {
        let max = self.size_axes(
            self.library_width(LengthProperty::MaxWidth).auto(false),
            self.library_height(LengthProperty::MaxHeight).auto(false),
        );
        let mut max = self.with_held_cross_size(max, |held| held.max);
        let [width, height] = self.context.unbounded_max;
        let unbounded = LengthPercentageAuto::length(crate::length::sanitize(f32::INFINITY));
        if width && max.width.is_auto() {
            max.width = unbounded;
        }
        if height && max.height.is_auto() {
            max.height = unbounded;
        }
        max
    }
    /// `limit`, a minimum or maximum size, with the side of the cross axis of a
    /// flex item replaced by the cross size the item states where
    /// [`HeldCrossSize`] holds it.
    #[inline]
    fn with_held_cross_size(
        &self,
        mut limit: Size<LengthPercentageAuto>,
        is_held: impl FnOnce(&HeldCrossSize) -> bool,
    ) -> Size<LengthPercentageAuto> {
        let Some(held) = self.context.held_cross_size.filter(is_held) else {
            return limit;
        };
        let stated = self.size_axes(
            self.library_width(LengthProperty::Width).auto(false),
            self.library_height(LengthProperty::Height).auto(false),
        );
        match (held.axis, held.size) {
            (Axis::X, Some(size)) => limit.width = LengthPercentageAuto::length(size),
            (Axis::Y, Some(size)) => limit.height = LengthPercentageAuto::length(size),
            (Axis::X, None) => limit.width = stated.width,
            (Axis::Y, None) => limit.height = stated.height,
        }
        limit
    }
    /// The preferred aspect ratio after projection into the returned axes.
    #[inline]
    pub fn aspect_ratio(&self) -> Option<f32> {
        // The measured table supplies its owned size; a ratio transfer must
        // not replace that size before measurement.
        if self.table_owns_measured_height()
            || self.collapsing_table_height
            || self.collapsing_table_width
            || self.hidden_aspect_ratio
        {
            return None;
        }
        if matches!(
            self.context.grid_item_ratio,
            crate::GridItemRatio::MeasuredByItem { .. } | crate::GridItemRatio::Replaced
        ) {
            return None;
        }
        if self.context.oof_height_follows_width {
            return None;
        }
        match self.context.flex_item_ratio {
            FlexItemRatio::CrossFollowsMain => return None,
            FlexItemRatio::BasisFromCross => return self.stated_aspect_ratio(),
            FlexItemRatio::Declared => {}
        }
        // A percentage size that resolves leaves the ratio nothing to do,
        // except that the ratio carries a `min-*` or `max-*` size across to the
        // other axis and clamps the size stated there. Only a box without those
        // keeps the ratio for the measures in which the percentage is cyclic.
        self.projected_aspect_ratio(true, || !self.states_min_or_max_size())
    }
    /// The preferred aspect ratio as block flow reads it.
    ///
    /// A percentage size keeps the ratio even when the box states a `min-*` or
    /// `max-*` size. Block flow knows whether the percentage resolves, and it
    /// carries a bound across the ratio only into an axis whose size is `auto`,
    /// so a percentage that resolves leaves the ratio nothing to do, while one
    /// that does not still gets the size the ratio gives and the bounds that
    /// clamp it.
    #[inline]
    pub fn block_aspect_ratio(&self) -> Option<f32> {
        self.projected_aspect_ratio(true, || true)
    }
    /// The preferred aspect ratio the style states, after projection into the
    /// returned axes, whether or not the sizes the box states leave it anything
    /// to do.
    #[inline]
    pub fn stated_aspect_ratio(&self) -> Option<f32> {
        self.projected_aspect_ratio(false, || true)
    }
    /// [`Self::aspect_ratio`], where `sizes_matter` says whether the ratio is
    /// dropped for a box that states both sizes, and `keep_for_percentage` says
    /// whether a percentage size keeps the ratio. The latter is asked only when
    /// a percentage size is what makes the box keep it.
    fn projected_aspect_ratio(
        &self,
        sizes_matter: bool,
        keep_for_percentage: impl FnOnce() -> bool,
    ) -> Option<f32> {
        let c = &*self.prepared.values;
        let ratio = if let Some(value) = self.overrides().find_map(|entry| match entry {
            OverrideKind::AspectRatio(value) => Some(value),
            _ => None,
        }) {
            value
        } else if !sizes_matter {
            c.aspect_ratio.preferred(None)
        } else {
            let width = self.base_length(LengthProperty::Width).value;
            let height = self.base_length(LengthProperty::Height).value;
            let contained = self.flags().contains(StyleFlags::CONTAIN_WIDTH);
            preferred_aspect_ratio_with(
                c.aspect_ratio,
                width.as_ref(),
                height.as_ref(),
                None,
                contained,
                false,
            )
            .or_else(|| {
                preferred_aspect_ratio_with(
                    c.aspect_ratio,
                    width.as_ref(),
                    height.as_ref(),
                    None,
                    contained,
                    true,
                )
                .filter(|_| keep_for_percentage())
            })
        };
        if self.geometry_transposed() {
            ratio.map(|r| 1.0 / r)
        } else {
            ratio
        }
    }
    /// Whether the box states a minimum or maximum size in either axis.
    fn states_min_or_max_size(&self) -> bool {
        let (min, max) = (self.min_size(), self.max_size());
        !(min.width.is_auto()
            && min.height.is_auto()
            && max.width.is_auto()
            && max.height.is_auto())
    }
    /// The top edge from [`Self::margin`].
    #[inline]
    pub fn margin_top(&self) -> LengthPercentageAuto {
        self.vertical_margin(|edges| edges.top)
    }

    /// The bottom edge from [`Self::margin`].
    #[inline]
    pub fn margin_bottom(&self) -> LengthPercentageAuto {
        self.vertical_margin(|edges| edges.bottom)
    }

    #[inline]
    fn vertical_margin(
        &self,
        select: impl FnOnce(Edges<LengthProperty>) -> LengthProperty,
    ) -> LengthPercentageAuto {
        use LengthProperty::*;
        let property = select(self.edges(MarginTop, MarginRight, MarginBottom, MarginLeft));
        let value = self.length(property).auto(true);
        if value.is_auto() && self.table_owns_stretch_height() {
            LengthPercentageAuto::length(0.0)
        } else {
            value
        }
    }

    /// The margin edges; `auto` is preserved except on a table-owned stretch
    /// height in the measurement-only view, where vertical auto margins are zero.
    #[inline]
    pub fn margin(&self) -> Edges<LengthPercentageAuto> {
        use LengthProperty::*;
        let mut margin = self.edges(
            self.length(MarginTop).auto(true),
            self.length(MarginRight).auto(true),
            self.length(MarginBottom).auto(true),
            self.length(MarginLeft).auto(true),
        );
        if self.table_owns_stretch_height() {
            if margin.top.is_auto() {
                margin.top = LengthPercentageAuto::length(0.0);
            }
            if margin.bottom.is_auto() {
                margin.bottom = LengthPercentageAuto::length(0.0);
            }
        }
        margin
    }
    /// The inset edges.
    #[inline]
    pub fn inset(&self) -> Edges<LengthPercentageAuto> {
        use LengthProperty::*;
        self.edges(
            self.length(Top).auto(false),
            self.length(Right).auto(false),
            self.length(Bottom).auto(false),
            self.length(Left).auto(false),
        )
    }
    /// The padding edges.
    #[inline]
    pub fn padding(&self) -> Edges<LengthPercentage> {
        use LengthProperty::*;
        if self.flags().contains(StyleFlags::COLLAPSING_TABLE) {
            // In the collapsing border model the table has no padding (CSS 2.1
            // section 17.6.2), whatever padding it states.
            return Edges::splat(LengthPercentage::ZERO);
        }
        let properties = [PaddingTop, PaddingRight, PaddingBottom, PaddingLeft];
        if let Some(padding) = self.context.resolved_padding {
            // A frozen frame has already resolved its baseline edges. Late
            // overrides replace only their projected sides, leaving the other
            // sides on the basis the frame captured.
            let from = self.edges(PaddingTop, PaddingRight, PaddingBottom, PaddingLeft);
            let current = self.percentage_edges(properties);
            let edge = |property, used, fallback| {
                if self.scoped_length(property).is_some() {
                    used
                } else {
                    LengthPercentage::length(fallback)
                }
            };
            return Edges {
                top: edge(from.top, current.top, padding.top),
                right: edge(from.right, current.right, padding.right),
                bottom: edge(from.bottom, current.bottom, padding.bottom),
                left: edge(from.left, current.left, padding.left),
            };
        }
        self.percentage_edges(properties)
    }
    /// The border edges.
    #[inline]
    pub fn border(&self) -> Edges<LengthPercentage> {
        use LengthProperty::*;
        self.percentage_edges([BorderTop, BorderRight, BorderBottom, BorderLeft])
    }
    /// The layout and paint containment.
    #[inline]
    pub fn contain(&self) -> values::Contain {
        let c = self.prepared.values.contain;
        match (c.contains(Contain::LAYOUT), c.contains(Contain::PAINT)) {
            (true, true) => values::Contain::CONTENT,
            (true, false) => values::Contain::LAYOUT,
            (false, true) => values::Contain::PAINT,
            _ => values::Contain::NONE,
        }
    }
}
pub(crate) fn overflow(value: OverflowValue) -> values::Overflow {
    match value {
        OverflowValue::Hidden => values::Overflow::Hidden,
        OverflowValue::Clip => values::Overflow::Clip,
        OverflowValue::Auto | OverflowValue::Scroll => values::Overflow::Scroll,
        _ => values::Overflow::Visible,
    }
}

impl LayoutStyleView<'_> {
    /// The physical clearance, including fragmentation-pass overrides.
    pub fn clear(&self) -> values::Clear {
        let value = self
            .overrides()
            .find_map(|entry| match entry {
                OverrideKind::Clear(value) => Some(value),
                _ => None,
            })
            .unwrap_or(self.prepared.values.clear);
        clear(value)
    }
}

pub(crate) fn clear(value: raikiri_style::property::ClearValue) -> values::Clear {
    use raikiri_style::property::ClearValue as C;
    match value {
        C::Left => values::Clear::Left,
        C::Right => values::Clear::Right,
        C::Both => values::Clear::Both,
        _ => values::Clear::None,
    }
}

/// Whether a content box with an `auto` width is sized as a border box: one
/// with side borders, but no padding or border on the vertical axis. With no
/// width and no vertical edges to measure, the two boxes size it the same.
/// They do not where a `min-width`, a `max-width` or a length `flex-basis`,
/// which `box-sizing` applies to, or an aspect ratio, which relates the
/// content box, or the natural size of a replaced element takes part, so
/// those keep `content-box`. The `auto` width is the caller's to check.
#[doc(hidden)]
pub fn sized_as_border_box(c: &raikiri_style::ComputedValues, replaced: bool) -> bool {
    let side_borders = c.border.left.width().px() > 0.0 || c.border.right.width().px() > 0.0;
    let vertical_clean = c.border.top.width().px() == 0.0
        && c.border.bottom.width().px() == 0.0
        && matches!(
            c.padding.top,
            raikiri_style::ComputedPadding::Linear(P::Px(0.0) | P::Percent(0.0))
        )
        && matches!(
            c.padding.bottom,
            raikiri_style::ComputedPadding::Linear(P::Px(0.0) | P::Percent(0.0))
        );
    let width_bounds_neutral = matches!(c.min_width, L::Auto | L::Px(0.0) | L::Percent(0.0))
        && matches!(c.max_width, L::Auto)
        && !matches!(
            c.flex_basis,
            raikiri_style::ComputedFlexBasis::Px(_)
                | raikiri_style::ComputedFlexBasis::Percent(_)
                | raikiri_style::ComputedFlexBasis::Calc(_)
        );
    side_borders
        && vertical_clean
        && width_bounds_neutral
        && c.aspect_ratio.preferred(None).is_none()
        && !replaced
}

/// Preferred ratio after automatic-size and containment policy, before axis projection.
#[doc(hidden)]
pub fn preferred_aspect_ratio(
    ratio: raikiri_style::property::AspectRatioValue,
    width: &L,
    height: &L,
    natural: Option<f32>,
    size_contained: bool,
) -> Option<f32> {
    preferred_aspect_ratio_with(ratio, width, height, natural, size_contained, true)
}

/// [`preferred_aspect_ratio`], where `cyclic_percentage` says whether a
/// percentage size counts as `auto`: it is cyclic while an intrinsic size is
/// measured and then behaves as `auto` (CSS Sizing 3 §5.2.1). A definite basis
/// resolves both sizes and leaves the ratio nothing to do.
fn preferred_aspect_ratio_with(
    ratio: raikiri_style::property::AspectRatioValue,
    width: &L,
    height: &L,
    natural: Option<f32>,
    size_contained: bool,
    cyclic_percentage: bool,
) -> Option<f32> {
    let cyclic = |size: &L| match size {
        L::Auto => true,
        L::Percent(_) => cyclic_percentage,
        L::Calc(calc) => cyclic_percentage && calc.percent != 0.0,
        L::Math(expression) => cyclic_percentage && expression.has_percentage(),
        _ => false,
    };
    // A `stretch` height fills a containing block that may have no definite
    // height, and then behaves as `auto`: like a percentage, it leaves the
    // ratio its work where it does not resolve. A `stretch` width always
    // resolves, so the ratio has nothing to do for it.
    let stretch_height = cyclic_percentage && matches!(height, L::Stretch);
    if cyclic(width)
        || (natural.is_none() && !size_contained && width.is_content_keyword())
        || cyclic(height)
        || stretch_height
    {
        ratio.preferred(natural)
    } else {
        None
    }
}
