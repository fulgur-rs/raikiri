use crate::overrides::OverrideKind;
use crate::values::LengthPercentage;
use crate::*;
use raikiri_layout_geometry::{Edges, Size};
use raikiri_style::{ComputedLengthPercentageOrAuto as L, ComputedLengthPercentageOrCalc as P};
use std::borrow::Cow;

/// A lightweight query over borrowed computed values and prepared context.
///
/// Taffy getter results may contain raw calc handles. Their owners must
/// remain alive until the algorithm has finished resolving those handles.
#[derive(Clone, Copy)]
#[doc(hidden)]
pub struct LayoutStyleView<'a> {
    pub(crate) prepared: &'a PreparedStyle<'a>,
    pub(crate) context: ViewContext,
    pub(crate) use_prepared_claims: bool,
    pass: OverrideLayer<'a>,
    scoped: OverrideLayer<'a>,
    /// Whether either layer holds an entry: most queries find none and skip
    /// the scan.
    has_overrides: bool,
    /// Whether an out-of-flow box takes its physical vertical alignment from
    /// `justify-self` and its physical horizontal one from `align-self`.
    pub(crate) swapped_oof_alignment: bool,
    /// Whether the layout library is told nothing of the height of a table
    /// that owns it (see [`Self::with_hidden_table_height`]).
    hidden_table_height: bool,
    /// Whether the `min-height` of such a table stays in sight of the layout
    /// library (see [`Self::with_visible_table_min_height`]).
    visible_table_min_height: bool,
    pub(crate) collapsing_table_height: bool,
    pub(crate) collapsing_table_width: bool,
    pub(crate) table_item_align_self: Option<values::AlignSelf>,
    pub(crate) table_item_justify_self: Option<values::AlignSelf>,
    /// Whether the layout library is told of no preferred aspect ratio (see
    /// [`Self::with_hidden_aspect_ratio`]).
    pub(crate) hidden_aspect_ratio: bool,
}
#[derive(Clone, Copy)]
enum OverrideLayer<'a> {
    Borrowed(&'a [PropertyOverride<'a>]),
    Owned(&'a [OwnedPropertyOverride]),
}
impl<'a> OverrideLayer<'a> {
    fn len(self) -> usize {
        match self {
            Self::Borrowed(values) => values.len(),
            Self::Owned(values) => values.len(),
        }
    }
    fn length(self, property: LengthProperty) -> Option<LengthValue<'a>> {
        match self {
            Self::Borrowed(entries) => entries.iter().rev().find_map(|entry| match &entry.0 {
                OverrideKind::Length(key, value) if *key == property => Some(value.as_borrowed()),
                _ => None,
            }),
            Self::Owned(entries) => {
                let entry = entries
                    .iter()
                    .rev()
                    .find(|entry| entry.overrides_length(property))?;
                match entry.as_borrowed().0 {
                    OverrideKind::Length(_, value) => Some(value),
                    _ => unreachable!(), // cov:ignore: overrides_length selected an owned length entry
                }
            }
        }
    }
    fn get(self, index: usize) -> PropertyOverride<'a> {
        match self {
            Self::Borrowed(values) => values[index].as_borrowed(),
            Self::Owned(values) => values[index].as_borrowed(),
        }
    }
}
impl<'a> LayoutStyleView<'a> {
    /// Construct a query without cloning, scanning or allocating computed style.
    #[inline]
    pub const fn new(
        prepared: &'a PreparedStyle<'a>,
        context: ViewContext,
        pass: &'a [PropertyOverride<'a>],
        scoped: &'a [PropertyOverride<'a>],
    ) -> Self {
        Self {
            prepared,
            context,
            use_prepared_claims: true,
            pass: OverrideLayer::Borrowed(pass),
            scoped: OverrideLayer::Borrowed(scoped),
            has_overrides: !pass.is_empty() || !scoped.is_empty(),
            swapped_oof_alignment: false,
            hidden_table_height: false,
            visible_table_min_height: false,
            collapsing_table_height: false,
            collapsing_table_width: false,
            table_item_align_self: None,
            table_item_justify_self: None,
            hidden_aspect_ratio: false,
        }
    }
    /// Query owning override layers without allocating borrowed entry arrays.
    #[inline]
    pub const fn with_owned_overrides(
        prepared: &'a PreparedStyle<'a>,
        context: ViewContext,
        pass: &'a [OwnedPropertyOverride],
        scoped: &'a [OwnedPropertyOverride],
    ) -> Self {
        Self {
            prepared,
            context,
            use_prepared_claims: true,
            pass: OverrideLayer::Owned(pass),
            scoped: OverrideLayer::Owned(scoped),
            has_overrides: !pass.is_empty() || !scoped.is_empty(),
            swapped_oof_alignment: false,
            hidden_table_height: false,
            visible_table_min_height: false,
            collapsing_table_height: false,
            collapsing_table_width: false,
            table_item_align_self: None,
            table_item_justify_self: None,
            hidden_aspect_ratio: false,
        }
    }
    /// Preserve positioning-only containing-block claims for Flex/Grid queries.
    ///
    /// The generic view retains prepared claims for consumers that previously
    /// read the node's containing-block policy through the Core container path.
    #[inline]
    pub const fn for_flex_grid(mut self) -> Self {
        self.use_prepared_claims = false;
        self
    }

    /// Read the alignment of an out-of-flow box on the axes of a containing
    /// block with vertical axes.
    ///
    /// On the physical axes a vertical block axis is horizontal, so
    /// `align-self` aligns the box along the physical horizontal axis and
    /// `justify-self` along the physical vertical one (CSS Position 3 §5.2).
    /// The out-of-flow projection takes them the other way round otherwise.
    /// The post-pass that places a box in a vertical containing block afterwards reads
    /// `bridge_align_self` and `bridge_justify_self`, on the axes it resolves
    /// itself, and does not use the swapped view.
    #[inline]
    pub const fn with_swapped_oof_alignment(mut self) -> Self {
        self.swapped_oof_alignment = true;
        self
    }

    /// Read an absolutely positioned table as the box the layout library
    /// positions, which is the whole wrapper box: the grid and its caption.
    ///
    /// The `height` of a table is the height of its grid box, and the caption
    /// sits on top of that (CSS Tables 3 section 3), so the library cannot
    /// derive the wrapper's height from the `height`, `min-height` or
    /// `max-height` of the table. The view leaves them out. The library then
    /// measures the wrapper itself and places it by that height, and the
    /// table's layout, which still reads its own `height` and limits, sizes the
    /// grid box inside the wrapper. The positioner measures the result without
    /// applying stretch sizing or deriving a new height from an aspect ratio.
    /// For an authored stretch height, the table also owns the stretch-fit step
    /// and the positioner does not redistribute vertical auto margins again.
    #[inline]
    pub const fn with_hidden_table_height(mut self) -> Self {
        self.hidden_table_height = true;
        self
    }

    /// Tell the layout library of no preferred aspect ratio, while the box's
    /// own layout, which reads its style apart from this view, still keeps
    /// it. A grid item that is a scroll container has an automatic minimum
    /// size of zero, which a ratio read here would replace with the size the
    /// ratio carries over from its other axis.
    #[inline]
    pub const fn with_hidden_aspect_ratio(mut self) -> Self {
        self.hidden_aspect_ratio = true;
        self
    }

    /// Let an in-flow table measure the height its collapsed rows leave.
    /// The parent consumes that measurement instead of reapplying the grid's
    /// authored height or limits. An authored height must not become stretch
    /// merely because the library now reads it as auto.
    pub fn with_collapsing_table_height(
        mut self,
        align_items: values::AlignItems,
        justify_items: values::AlignItems,
        flex: bool,
    ) -> Self {
        let mut alignment = if flex {
            self.align_self().unwrap_or(align_items)
        } else if self.geometry_transposed() {
            self.bridge_justify_self().unwrap_or(justify_items)
        } else {
            self.bridge_align_self().unwrap_or(align_items)
        };
        if !self.length(LengthProperty::Height).dimension().is_auto()
            && matches!(
                alignment.keyword,
                values::AlignItemsKeyword::Normal | values::AlignItemsKeyword::Stretch
            )
        {
            alignment.keyword = values::AlignItemsKeyword::Start;
        }
        if !flex && self.geometry_transposed() {
            self.table_item_justify_self = Some(alignment);
        } else {
            self.table_item_align_self = Some(alignment);
        }
        self.hidden_table_height = true;
        self.collapsing_table_height = true;
        self
    }

    /// Leave the `min-height` of a table whose height this view hides (see
    /// [`Self::with_collapsing_table_height`]) for the layout library to read.
    ///
    /// The `height` and limits of a table with a caption in flow are those of
    /// its grid box, and the caption comes on top of them (CSS Tables 3
    /// section 3), so the library measures the whole wrapper box instead. A
    /// grid still takes the `min-height` for the minimum contribution of such
    /// an item to the tracks it spans, as Chromium does, though the table lays
    /// its grid box out at that height and its caption on top of it. A flex
    /// row reads it as the minimum of the item's cross size, which the
    /// measured wrapper box never falls under.
    #[inline]
    pub const fn with_visible_table_min_height(mut self) -> Self {
        self.visible_table_min_height = true;
        self
    }

    /// Let a vertical table measure the width its collapsed rows leave.
    /// The parent consumes that width without reapplying authored limits or
    /// deriving another width from its aspect ratio.
    pub fn with_collapsing_table_width(
        mut self,
        align_items: values::AlignItems,
        justify_items: values::AlignItems,
        flex: bool,
    ) -> Self {
        let mut alignment = if flex {
            self.align_self().unwrap_or(align_items)
        } else if self.geometry_transposed() {
            self.bridge_align_self().unwrap_or(align_items)
        } else {
            self.bridge_justify_self().unwrap_or(justify_items)
        };
        if !self.length(LengthProperty::Width).dimension().is_auto()
            && matches!(
                alignment.keyword,
                values::AlignItemsKeyword::Normal | values::AlignItemsKeyword::Stretch
            )
        {
            alignment.keyword = values::AlignItemsKeyword::Start;
        }
        if !flex && !self.geometry_transposed() {
            self.table_item_justify_self = Some(alignment);
        } else {
            self.table_item_align_self = Some(alignment);
        }
        self.collapsing_table_width = true;
        self
    }

    /// The horizontal size as read by a table's measuring parent.
    #[inline]
    pub(crate) fn library_width(&self, property: LengthProperty) -> LengthValue<'a> {
        if self.collapsing_table_width {
            self.with_payload(Cow::Owned(L::Auto), property)
        } else {
            self.length(property)
        }
    }

    /// Whether the positioning library consumes the table's measured wrapper
    /// height instead of sizing that wrapper itself.
    #[inline]
    pub(crate) fn table_owns_measured_height(&self) -> bool {
        self.hidden_table_height && !self.collapsing_table_height
    }

    /// Whether the table resolves its authored stretch height before the
    /// positioning library consumes this measurement-only view.
    #[inline]
    pub(crate) fn table_owns_stretch_height(&self) -> bool {
        self.table_owns_measured_height()
            && matches!(
                self.length(LengthProperty::Height).value.as_ref(),
                L::Stretch
            )
    }

    /// The length of the vertical size `property` as the layout library reads
    /// it.
    #[inline]
    pub(crate) fn library_height(&self, property: LengthProperty) -> LengthValue<'a> {
        if self.hidden_table_height
            && !(self.visible_table_min_height && matches!(property, LengthProperty::MinHeight))
        {
            return self.with_payload(Cow::Owned(L::Auto), property);
        }
        self.length(property)
    }

    /// The query-local context used by diagnostics and role-specific adapters.
    #[inline]
    pub const fn context(&self) -> ViewContext {
        self.context
    }

    /// Replace query-local context without preparing or allocating input.
    #[inline]
    pub const fn with_context(mut self, context: ViewContext) -> Self {
        self.context = context;
        self
    }

    /// Resolve a calc handle that a getter of this view returned.
    ///
    /// A handle names a calc payload the view reads: one prepared with the
    /// computed values, or one an override brought. Any other handle gives
    /// `None`, so a tool that compares getter results resolves only what the
    /// view itself holds, unlike `resolve_projected_calc`, which resolves any
    /// live payload.
    #[doc(hidden)]
    pub fn resolve_calc_handle(&self, handle: *const (), basis: f32) -> Option<f32> {
        let handle = handle.addr();
        let from_overrides = self.overrides().find_map(|entry| match entry {
            OverrideKind::Length(_, value) => {
                value.payload.filter(|payload| payload.handle() == handle)
            }
            _ => None,
        });
        from_overrides
            .or_else(|| self.prepared.payload_at(handle))
            .map(|payload| payload.resolve(basis))
    }

    /// The override of the alignment an out-of-flow box takes between its
    /// insets along one axis of the box: a scoped entry of either kind, then a
    /// pass entry that applies between the insets only, then any other pass
    /// entry.
    pub(crate) fn oof_alignment_override(&self, inline: bool) -> Option<Option<values::AlignSelf>> {
        if !self.has_overrides {
            return None;
        }
        // `Some((value, insets_only))` for an entry of this axis.
        let pick = |kind: OverrideKind<'_>| match kind {
            OverrideKind::AlignSelf(value) if !inline => Some((value, false)),
            OverrideKind::JustifySelf(value) if inline => Some((value, false)),
            OverrideKind::OofAlignSelf(value) if !inline => Some((value, true)),
            OverrideKind::OofJustifySelf(value) if inline => Some((value, true)),
            _ => None,
        };
        if let Some((value, _)) = (0..self.scoped.len())
            .rev()
            .find_map(|index| pick(self.scoped.get(index).0))
        {
            return Some(value);
        }
        let mut shared = None;
        for index in (0..self.pass.len()).rev() {
            match pick(self.pass.get(index).0) {
                Some((value, true)) => return Some(value),
                Some((value, false)) => {
                    shared.get_or_insert(value);
                }
                None => {}
            }
        }
        shared
    }
    pub(crate) fn overrides(&self) -> impl Iterator<Item = OverrideKind<'a>> {
        self.has_overrides
            .then(|| {
                (0..self.scoped.len())
                    .rev()
                    .map(|index| self.scoped.get(index).0)
                    .chain(
                        (0..self.pass.len())
                            .rev()
                            .map(|index| self.pass.get(index).0),
                    )
            })
            .into_iter()
            .flatten()
    }
    /// Padding before the positioning pass installs used physical edges.
    /// Intrinsic table measurements keep their own percentage basis; final
    /// layout consumes the scoped edges supplied by the containing block.
    pub fn intrinsic_table_padding(mut self) -> Edges<LengthPercentage> {
        self.scoped = OverrideLayer::Owned(&[]);
        self.has_overrides = self.pass.len() != 0;
        self.padding()
    }

    pub(crate) fn scoped_length(&self, property: LengthProperty) -> Option<LengthValue<'a>> {
        self.scoped.length(property)
    }
    #[inline]
    pub(crate) fn flags(&self) -> StyleFlags {
        self.prepared.metadata.flags
    }
    #[inline]
    pub(crate) fn vertical(&self) -> bool {
        self.context.layout_wm.is_vertical()
    }
    #[inline]
    pub(crate) fn length(&self, property: LengthProperty) -> LengthValue<'a> {
        if self.has_overrides {
            return self.overridden_length(property);
        }
        self.base_length(property)
    }

    fn overridden_length(&self, property: LengthProperty) -> LengthValue<'a> {
        self.scoped
            .length(property)
            .or_else(|| self.pass.length(property))
            .unwrap_or_else(|| self.base_length(property))
    }

    #[inline]
    pub(crate) fn base_length(&self, property: LengthProperty) -> LengthValue<'a> {
        // Constant properties become field loads before the caller converts
        // the value to a dimension or edge. Keep calc ownership on both paths.
        let flags = self.flags();
        if !flags.contains(StyleFlags::INLINE_BOX) && property.reads_scalar_directly(flags) {
            return self.with_payload(self.prepared.scalar(property), property);
        }
        self.adjusted_base_length(property)
    }

    fn adjusted_base_length(&self, property: LengthProperty) -> LengthValue<'a> {
        use LengthProperty::*;
        if self.flags().contains(StyleFlags::INLINE_BOX)
            && let Some(value) =
                property.inline_box_value(self.prepared.metadata.used_writing_mode.is_vertical())
        {
            return LengthValue {
                value: Cow::Owned(value),
                payload: None,
                resolved: false,
            };
        }
        let flags = self.flags();
        let mut source = property;
        if flags.contains(StyleFlags::VERTICAL_LOGICAL_SIZE)
            && self.prepared.values.vertical_logical_size.is_some()
        {
            source = match property {
                Width => LogicalWidth,
                Height => LogicalHeight,
                _ => property,
            };
        }
        if property == MinHeight
            && !self.vertical()
            && !flags.contains(StyleFlags::SOURCE_VERTICAL_DIRECTION)
            && self.prepared.values.cssom_writing_mode.is_vertical()
            && self.prepared.values.min_height == L::Auto
            && self.prepared.values.min_block_size.is_some()
        {
            source = MinBlock;
        }
        let mut value = self.prepared.scalar(source);
        let intrinsic = matches!(
            value.as_ref(),
            L::MinContent | L::MaxContent | L::FitContent | L::FitContentOf(_)
        );
        let ignore = match property {
            Width => {
                (flags.contains(StyleFlags::IGNORE_WIDTH_KEYWORD) && intrinsic)
                    || (flags.contains(StyleFlags::MIN_CONTENT_WIDTH_AUTO)
                        && value.as_ref() == &L::MinContent)
            }
            Height => flags.contains(StyleFlags::IGNORE_HEIGHT_KEYWORD) && intrinsic,
            MinWidth | MinHeight | MaxWidth | MaxHeight => {
                flags.contains(StyleFlags::IGNORE_LIMIT_KEYWORDS) && intrinsic
            }
            _ => false,
        } || (source == MinBlock
            && flags.contains(StyleFlags::IGNORE_LOGICAL_MIN_BLOCK));
        if ignore {
            value = Cow::Owned(L::Auto);
        }
        self.with_payload(value, source)
    }
    /// `value` with the calc owner prepared for `slot`, when it is a calc.
    #[inline]
    fn with_payload(&self, value: Cow<'a, L>, slot: LengthProperty) -> LengthValue<'a> {
        let payload = match value.as_ref() {
            L::Calc(_) | L::Math(_) | L::FitContentOf(P::Calc(_)) => {
                Some(self.prepared.payload(CalcSlot::Property(slot)))
            }
            _ => None,
        };
        LengthValue {
            value,
            payload,
            resolved: false,
        }
    }
    pub(crate) fn geometry_transposed(&self) -> bool {
        self.vertical()
            != matches!(
                self.context.bridge_projection,
                BridgeProjection::BlockTranspose { .. }
            )
    }
    pub(crate) fn size_axes<T>(&self, width: T, height: T) -> Size<T> {
        if self.geometry_transposed() {
            Size {
                width: height,
                height: width,
            }
        } else {
            Size { width, height }
        }
    }
    pub(crate) fn edges<T>(&self, top: T, right: T, bottom: T, left: T) -> Edges<T> {
        use raikiri_style::property::WritingMode::*;
        let rect = match self.context.layout_wm {
            VerticalRl | SidewaysRl => Edges {
                left: top,
                right: bottom,
                top: right,
                bottom: left,
            },
            VerticalLr | SidewaysLr => Edges {
                left: top,
                right: bottom,
                top: left,
                bottom: right,
            },
            _ => Edges {
                top,
                right,
                bottom,
                left,
            },
        };
        match self.context.bridge_projection {
            BridgeProjection::Identity => rect,
            BridgeProjection::BlockTranspose { right_to_left } => {
                let (top, bottom) = if right_to_left {
                    (rect.right, rect.left)
                } else {
                    (rect.left, rect.right)
                };
                Edges {
                    left: rect.top,
                    right: rect.bottom,
                    top,
                    bottom,
                }
            }
        }
    }

    #[inline]
    pub(crate) fn percentage_edges(
        &self,
        properties: [LengthProperty; 4],
    ) -> Edges<LengthPercentage> {
        let vertical_basis = match (self.context.percent_basis, self.context.block_item_basis) {
            (PercentBasis::Taffy, Some(basis)) => PercentBasis::Definite(basis),
            (basis, _) => basis,
        };
        if !self.vertical() && matches!(self.context.bridge_projection, BridgeProjection::Identity)
        {
            let [top, right, bottom, left] = properties;
            return Edges {
                top: self.length(top).lp(vertical_basis),
                bottom: self.length(bottom).lp(vertical_basis),
                left: self.length(left).lp(self.context.percent_basis),
                right: self.length(right).lp(self.context.percent_basis),
            };
        }
        let from = self.edges(0usize, 1, 2, 3);
        Edges {
            top: self.length(properties[from.top]).lp(vertical_basis),
            bottom: self.length(properties[from.bottom]).lp(vertical_basis),
            left: self
                .length(properties[from.left])
                .lp(self.context.percent_basis),
            right: self
                .length(properties[from.right])
                .lp(self.context.percent_basis),
        }
    }
}

#[cfg(test)]
mod tests;
