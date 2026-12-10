use crate::overrides::OverrideKind;
use crate::*;
use raikiri_layout_geometry::Size;
use raikiri_style::{
    ComputedFlexBasis,
    property::{
        AlignSelfValue, ContentAlignmentValue as C, ContentPosition as CP, FlexDirectionValue as D,
        FlexWrapValue as W, PositionValue, SelfAlignmentValue as A, SelfPosition as P, WritingMode,
    },
};

pub(crate) fn content(value: C) -> values::AlignContent {
    match value {
        C::Stretch => values::AlignContent::STRETCH,
        C::SpaceBetween => values::AlignContent::SPACE_BETWEEN,
        C::SpaceEvenly => values::AlignContent::SPACE_EVENLY,
        C::SpaceAround => values::AlignContent::SPACE_AROUND,
        C::Center => values::AlignContent::CENTER,
        // Content alignment shares no baseline, so `baseline` takes its
        // fallback alignment.
        C::Start | C::Baseline => values::AlignContent::START,
        C::End => values::AlignContent::END,
        C::FlexStart => values::AlignContent::FLEX_START,
        C::FlexEnd => values::AlignContent::FLEX_END,
        // Only a caller that knows the container can tell which edge is the
        // line-left one (see `line_relative_content`); read without it,
        // `left` and `right` are the edges of a left-to-right container.
        C::Left => values::AlignContent::START,
        C::Right => values::AlignContent::END,
        C::Safe(position) => values::AlignContent {
            safety: values::AlignmentSafety::Safe,
            ..content(position.alignment())
        },
        C::Unsafe(position) => values::AlignContent {
            safety: values::AlignmentSafety::Unsafe,
            ..content(position.alignment())
        },
        _ => values::AlignContent::NORMAL,
    }
}
/// The item alignment that the self alignment `value` asks for.
#[doc(hidden)]
pub fn items(value: A) -> values::AlignItems {
    match value {
        A::Stretch => values::AlignItems::STRETCH,
        A::Center | A::AnchorCenter => values::AlignItems::CENTER,
        A::Start => values::AlignItems::START,
        A::End => values::AlignItems::END,
        A::FlexStart => values::AlignItems::FLEX_START,
        A::FlexEnd => values::AlignItems::FLEX_END,
        A::SelfStart => values::AlignItems::SELF_START,
        A::SelfEnd => values::AlignItems::SELF_END,
        // Only a caller that knows the alignment container can tell which
        // inline edge is the line-left one (see `line_relative`); read
        // without it, `left` and `right` are the edges of a left-to-right
        // container.
        A::Left => values::AlignItems::START,
        A::Right => values::AlignItems::END,
        A::Safe(position) => values::AlignItems {
            safety: values::AlignmentSafety::Safe,
            ..items(position.alignment())
        },
        A::Unsafe(position) => values::AlignItems {
            safety: values::AlignmentSafety::Unsafe,
            ..items(position.alignment())
        },
        A::Baseline | A::LastBaseline => values::AlignItems::BASELINE,
        _ => values::AlignItems::NORMAL,
    }
}
/// The self alignment `value` with `left` and `right` resolved to `start` and
/// `end` in an alignment container whose inline start is its line-right edge
/// when `rtl` (CSS Box Alignment 3 §6.1: `left` aligns with the line-left edge
/// of the alignment container). Line-left is the inline start of a
/// left-to-right line in every writing mode, so only the direction decides.
// spec: https://www.w3.org/TR/css-align-3/#valdef-justify-self-left
#[doc(hidden)]
#[must_use]
pub fn line_relative(value: A, rtl: bool) -> A {
    let resolve = |position| match position {
        P::Left if rtl => P::End,
        P::Left => P::Start,
        P::Right if rtl => P::Start,
        P::Right => P::End,
        other => other,
    };
    match value {
        A::Safe(position) => A::Safe(resolve(position)),
        A::Unsafe(position) => A::Unsafe(resolve(position)),
        A::Left => resolve(P::Left).alignment(),
        A::Right => resolve(P::Right).alignment(),
        other => other,
    }
}
/// The content alignment `value` with `left` and `right` resolved to `start`
/// or `end` (CSS Box Alignment 3 §5.1). `left_is_end` tells whether the left
/// edge the keywords name is the end of the axis; `None` stands for an axis
/// with no left edge, along which both keywords behave as `start`.
// spec: https://www.w3.org/TR/css-align-3/#valdef-justify-content-left
#[doc(hidden)]
#[must_use]
pub fn line_relative_content(value: C, left_is_end: Option<bool>) -> C {
    let resolve = |position| match (position, left_is_end) {
        (CP::Left | CP::Right, None) => CP::Start,
        (CP::Left, Some(true)) | (CP::Right, Some(false)) => CP::End,
        (CP::Left | CP::Right, Some(_)) => CP::Start,
        (other, _) => other,
    };
    match value {
        C::Safe(position) => C::Safe(resolve(position)),
        C::Unsafe(position) => C::Unsafe(resolve(position)),
        C::Left => resolve(CP::Left).alignment(),
        C::Right => resolve(CP::Right).alignment(),
        other => other,
    }
}
impl LayoutStyleView<'_> {
    /// The self alignment along an axis. An absolutely positioned box takes no
    /// part in baseline alignment: `last baseline` aligns it to the `end` of
    /// its alignment container with the default overflow alignment, as
    /// Chromium does, and `baseline` to its `safe start`.
    pub(crate) fn self_alignment(&self, inline: bool) -> Option<values::AlignSelf> {
        if let Some(value) = self.overrides().find_map(|o| match o {
            OverrideKind::AlignSelf(v) if !inline => Some(v),
            OverrideKind::JustifySelf(v) if inline => Some(v),
            _ => None,
        }) {
            return value;
        }
        self.computed_self_alignment(inline)
    }
    /// The self-alignment an out-of-flow box takes between its insets, which
    /// an override for that alignment only takes over from the one it shares
    /// with its static position.
    pub(crate) fn oof_self_alignment(&self, inline: bool) -> Option<values::AlignSelf> {
        match self.oof_alignment_override(inline) {
            Some(value) => value,
            None => self.computed_self_alignment(inline),
        }
    }
    /// The self-alignment along one axis that the computed value gives.
    fn computed_self_alignment(&self, inline: bool) -> Option<values::AlignSelf> {
        let c = &*self.prepared.values;
        let value = if inline { c.justify_self } else { c.align_self };
        match value {
            AlignSelfValue::Value(A::LastBaseline)
                if matches!(c.position, PositionValue::Absolute | PositionValue::Fixed) =>
            {
                Some(values::AlignItems::END)
            }
            AlignSelfValue::Value(A::Baseline)
                if matches!(c.position, PositionValue::Absolute | PositionValue::Fixed) =>
            {
                Some(values::AlignItems {
                    keyword: values::AlignItemsKeyword::Baseline,
                    safety: values::AlignmentSafety::Safe,
                })
            }
            AlignSelfValue::Value(A::Normal) => Some(values::AlignItems::NORMAL),
            AlignSelfValue::Value(value) => Some(items(value)),
            _ => None,
        }
    }
    /// The row and column gaps.
    #[inline]
    pub fn gap(&self) -> Size<values::LengthPercentage> {
        // Grid columns/rows and gaps keep their CSS inline/block semantics.
        Size {
            width: self
                .length(LengthProperty::ColumnGap)
                .lp(PercentBasis::Taffy),
            height: self.length(LengthProperty::RowGap).lp(PercentBasis::Taffy),
        }
    }
    /// Whether the main axis of a flex container runs along its rows, as
    /// `row` and `row-reverse` do, rather than along its columns.
    #[inline]
    pub fn flex_direction_is_row(&self) -> bool {
        !matches!(
            self.prepared.values.flex_direction,
            D::Column | D::ColumnReverse
        )
    }
    /// Whether the main axis of a flex container runs from its end edge to
    /// its start edge, as `row-reverse` and `column-reverse` do.
    #[inline]
    pub fn flex_direction_is_reversed(&self) -> bool {
        matches!(
            self.prepared.values.flex_direction,
            D::RowReverse | D::ColumnReverse
        )
    }
    /// Whether a flex container wraps its items onto more lines when they do
    /// not fit.
    #[inline]
    pub fn flex_wraps(&self) -> bool {
        self.prepared.values.flex_wrap != W::NoWrap
    }
    /// Whether new flex lines are stacked in reverse cross-axis order.
    #[inline]
    pub fn flex_lines_are_reversed(&self) -> bool {
        self.prepared.values.flex_wrap == W::WrapReverse
    }
    /// How a container distributes free space along its main axis.
    #[inline]
    pub fn justify_content(&self) -> values::AlignContent {
        let c = &*self.prepared.values;
        let left_is_end =
            if !self.flags().contains(StyleFlags::FLEX) || self.flex_direction_is_row() {
                // Grid and row flex containers justify along their inline axis,
                // where `left` and `right` are the line-left and line-right edges.
                Some(self.line_left_is_inline_end())
            } else if self.uses_vertical_direction() {
                // The block axis of a column flex container in a vertical writing
                // mode is horizontal, and the keywords name its physical edges, as
                // in Chromium.
                Some(!matches!(
                    c.cssom_writing_mode,
                    WritingMode::VerticalLr | WritingMode::SidewaysLr
                ))
            } else {
                None
            };
        content(line_relative_content(c.justify_content, left_is_end))
    }
    /// The default cross-axis alignment of the items of a container.
    #[inline]
    pub fn align_items(&self) -> values::AlignItems {
        items(self.prepared.values.align_items)
    }
    /// The flex basis of a flex item.
    #[inline]
    pub fn flex_basis(&self) -> values::Dimension {
        if matches!(self.prepared.values.flex_basis, ComputedFlexBasis::Content) {
            if self
                .overrides()
                .any(|entry| matches!(entry, OverrideKind::Length(LengthProperty::FlexBasis, _)))
            {
                self.length(LengthProperty::FlexBasis).dimension()
            } else {
                values::Dimension::content()
            }
        } else {
            self.length(LengthProperty::FlexBasis).dimension()
        }
    }
    /// The flex grow factor of a flex item, including an intrinsic-probe override.
    #[inline]
    pub fn flex_grow(&self) -> f32 {
        self.overrides()
            .find_map(|o| match o {
                OverrideKind::FlexGrow(v) => Some(v),
                _ => None,
            })
            .unwrap_or(self.prepared.values.flex_grow)
    }
    /// The flex shrink factor of a flex item, including an intrinsic-probe override.
    #[inline]
    pub fn flex_shrink(&self) -> f32 {
        self.overrides()
            .find_map(|o| match o {
                OverrideKind::FlexShrink(v) => Some(v),
                _ => None,
            })
            .unwrap_or(self.prepared.values.flex_shrink)
    }
    /// The self alignment of a flex item along the axis `align_axis_is_inline` selects.
    ///
    /// Grid and out-of-flow items read [`Self::bridge_align_self`] and
    /// [`Self::bridge_justify_self`] instead.
    #[inline]
    pub fn align_self(&self) -> Option<values::AlignSelf> {
        self.table_item_align_self
            .or_else(|| self.self_alignment(self.context.align_axis_is_inline))
    }
}
