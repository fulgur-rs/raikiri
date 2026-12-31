use raikiri_style::property::WritingMode;

/// A physical axis before projection into layout coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum Axis {
    /// Physical width or columns.
    X,
    /// Physical height or rows.
    Y,
}

/// A scalar length property, including preparation-only logical sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum LengthProperty {
    /// The width value.
    Width,
    /// The height value.
    Height,
    /// The min width value.
    MinWidth,
    /// The min height value.
    MinHeight,
    /// The max width value.
    MaxWidth,
    /// The max height value.
    MaxHeight,
    /// The margin top value.
    MarginTop,
    /// The margin right value.
    MarginRight,
    /// The margin bottom value.
    MarginBottom,
    /// The margin left value.
    MarginLeft,
    /// The padding top value.
    PaddingTop,
    /// The padding right value.
    PaddingRight,
    /// The padding bottom value.
    PaddingBottom,
    /// The padding left value.
    PaddingLeft,
    /// The border top value.
    BorderTop,
    /// The border right value.
    BorderRight,
    /// The border bottom value.
    BorderBottom,
    /// The border left value.
    BorderLeft,
    /// The top value.
    Top,
    /// The right value.
    Right,
    /// The bottom value.
    Bottom,
    /// The left value.
    Left,
    /// The flex basis value.
    FlexBasis,
    /// The column gap value.
    ColumnGap,
    /// The row gap value.
    RowGap,
    /// The logical width value.
    LogicalWidth,
    /// The logical height value.
    LogicalHeight,
    /// The min block value.
    MinBlock,
}
impl LengthProperty {
    /// Whether no logical alias or keyword policy can affect the scalar.
    /// The inline box policy takes precedence over this shortcut.
    #[inline]
    pub(crate) fn reads_scalar_directly(self, flags: StyleFlags) -> bool {
        match self {
            Self::Width => {
                !flags.contains(StyleFlags::VERTICAL_LOGICAL_SIZE)
                    && !flags.contains(StyleFlags::IGNORE_WIDTH_KEYWORD)
                    && !flags.contains(StyleFlags::MIN_CONTENT_WIDTH_AUTO)
            }
            Self::Height => {
                !flags.contains(StyleFlags::VERTICAL_LOGICAL_SIZE)
                    && !flags.contains(StyleFlags::IGNORE_HEIGHT_KEYWORD)
            }
            Self::MinWidth | Self::MaxWidth | Self::MaxHeight => {
                !flags.contains(StyleFlags::IGNORE_LIMIT_KEYWORDS)
            }
            // Even without flags, min-height can come from min-block-size.
            Self::MinHeight | Self::MinBlock => false,
            _ => true,
        }
    }
    /// The value a non-atomic inline box takes for a property that does not
    /// apply to it, or `None` for one that does.
    ///
    /// The sizes are `auto`; the block-axis margins, padding and border are
    /// zero, so they neither move the box nor change the size of the
    /// lines around it (CSS 2.1 sections 8.3, 10.3.1 and 10.6.1).
    /// The axis belongs to the source box, before query projection.
    pub(crate) fn inline_box_value(
        self,
        vertical: bool,
    ) -> Option<raikiri_style::ComputedLengthPercentageOrAuto> {
        use raikiri_style::ComputedLengthPercentageOrAuto as L;
        match self {
            Self::Width
            | Self::Height
            | Self::MinWidth
            | Self::MinHeight
            | Self::MaxWidth
            | Self::MaxHeight => Some(L::Auto),
            Self::MarginTop
            | Self::MarginBottom
            | Self::PaddingTop
            | Self::PaddingBottom
            | Self::BorderTop
            | Self::BorderBottom
                if !vertical =>
            {
                Some(L::Px(0.0))
            }
            Self::MarginLeft
            | Self::MarginRight
            | Self::PaddingLeft
            | Self::PaddingRight
            | Self::BorderLeft
            | Self::BorderRight
                if vertical =>
            {
                Some(L::Px(0.0))
            }
            _ => None,
        }
    }
    pub(crate) fn non_negative(self) -> bool {
        !matches!(
            self,
            Self::MarginTop
                | Self::MarginRight
                | Self::MarginBottom
                | Self::MarginLeft
                | Self::Top
                | Self::Right
                | Self::Bottom
                | Self::Left
        )
    }
}

/// Node-dependent facts computed by the DOM adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct StyleFlags(u32);
impl StyleFlags {
    /// Prepared block policy.
    pub const BLOCK: Self = Self(1 << 0);
    /// Prepared compressible replaced policy.
    pub const COMPRESSIBLE_REPLACED: Self = Self(1 << 1);
    /// Prepared replaced policy.
    pub const REPLACED: Self = Self(1 << 2);
    /// Prepared hidden policy.
    pub const HIDDEN: Self = Self(1 << 3);
    /// Prepared ignore width keyword policy.
    pub const IGNORE_WIDTH_KEYWORD: Self = Self(1 << 4);
    /// Prepared ignore height keyword policy.
    pub const IGNORE_HEIGHT_KEYWORD: Self = Self(1 << 5);
    /// Prepared ignore limit keywords policy.
    pub const IGNORE_LIMIT_KEYWORDS: Self = Self(1 << 6);
    /// Prepared min content width auto policy.
    pub const MIN_CONTENT_WIDTH_AUTO: Self = Self(1 << 7);
    /// Prepared ignore logical min block policy.
    pub const IGNORE_LOGICAL_MIN_BLOCK: Self = Self(1 << 8);
    /// Prepared vertical logical size policy.
    pub const VERTICAL_LOGICAL_SIZE: Self = Self(1 << 9);
    /// Prepared contain width policy.
    pub const CONTAIN_WIDTH: Self = Self(1 << 10);
    /// Prepared contain height policy.
    pub const CONTAIN_HEIGHT: Self = Self(1 << 11);
    /// Direction follows the source box's vertical axes even for physical size queries.
    pub const SOURCE_VERTICAL_DIRECTION: Self = Self(1 << 12);
    /// Prepared inline formatting context.
    pub const IFC: Self = Self(1 << 13);
    /// Prepared flex formatting context.
    pub const FLEX: Self = Self(1 << 14);
    /// Prepared grid formatting context.
    pub const GRID: Self = Self(1 << 15);
    /// Prepared table formatting context.
    pub const TABLE: Self = Self(1 << 16);
    /// Prepared multicol formatting context.
    pub const MULTICOL: Self = Self(1 << 17);
    /// Prepared text leaf classification.
    pub const TEXT: Self = Self(1 << 18);
    /// A block-level table (`display: table`) in a block formatting context.
    pub const BLOCK_TABLE: Self = Self(1 << 19);
    /// CSS table identity in out-of-flow layout.
    pub const OOF_TABLE: Self = Self(1 << 20);
    /// A non-atomic inline box: sizes and block-axis margins, padding and
    /// border do not apply to it (CSS 2.1 sections 8.3, 10.3.1 and 10.6.1).
    pub const INLINE_BOX: Self = Self(1 << 21);
    /// A block-level box that keeps its border box clear of the margin boxes
    /// of the floats in its formatting context without establishing one: a
    /// replaced element, or a form control that behaves as one (CSS 2.1
    /// section 9.5).
    pub const AVOIDS_FLOATS: Self = Self(1 << 22);
    /// A used table-cell box, after blockification.
    pub const TABLE_CELL: Self = Self(1 << 23);
    /// An HTML `button` laid out as a block container: its content is
    /// centered along the block axis whatever its `align-content` says
    /// (HTML Standard, "Button layout").
    pub const CENTERED_CONTENT: Self = Self(1 << 24);
    /// A table box in the collapsing border model, which has no padding
    /// (CSS 2.1 section 17.6.2).
    pub const COLLAPSING_TABLE: Self = Self(1 << 25);
    /// No prepared facts.
    pub const EMPTY: Self = Self(0);
    /// Combine prepared facts.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    /// Remove prepared facts before publishing refreshed adapter inputs.
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
    /// Whether a fact is set.
    pub const fn contains(self, flag: Self) -> bool {
        self.0 & flag.0 == flag.0
    }
}
impl Default for StyleFlags {
    fn default() -> Self {
        Self::BLOCK
    }
}

/// Box facts independent of a particular layout invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct StyleMetadata {
    /// Prepared identity and sizing policy.
    pub flags: StyleFlags,
    /// The box's own used writing mode.
    pub used_writing_mode: WritingMode,
    /// Explicit containing-block policy; None uses positioning.
    pub claims: Option<crate::values::ContainingBlockClaims>,
}
impl Default for StyleMetadata {
    fn default() -> Self {
        Self {
            flags: StyleFlags::default(),
            used_writing_mode: WritingMode::HorizontalTb,
            claims: None,
        }
    }
}

/// How percentage edges are resolved before reaching Taffy.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[doc(hidden)]
pub enum PercentBasis {
    /// Leave resolution to Taffy.
    #[default]
    Taffy,
    /// Resolve using this definite inline-size basis.
    Definite(f32),
    /// Resolve using an indefinite basis (percentage contributes zero).
    Indefinite,
}

/// Geometry conversion applied after the existing bridge policy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[doc(hidden)]
pub enum BridgeProjection {
    /// Preserve the bridge geometry.
    #[default]
    Identity,
    /// Preserve the existing vertical block snapshot conversion.
    BlockTranspose {
        /// Whether physical block-start is the right edge.
        right_to_left: bool,
    },
}

/// Containing-block policy selected by the consuming algorithm.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[doc(hidden)]
pub enum ClaimsPolicy {
    /// Use the node's prepared containing-block facts.
    #[default]
    Prepared,
    /// Preserve the legacy positioning-only trait result.
    Positioning,
}

/// The aspect ratio a flex item reports to the flex algorithm.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[doc(hidden)]
pub enum FlexItemRatio {
    /// The preferred aspect ratio of the box.
    #[default]
    Declared,
    /// None. The item states its main size and leaves its cross size `auto`,
    /// so the cross size follows from the main size the item ends up with once
    /// it has flexed. The flex algorithm would instead derive it from the main
    /// size the item states, which flexing may well change.
    CrossFollowsMain,
    /// The ratio the style states, even though the item states both sizes. A
    /// flex basis of `content` ignores the main size, so the flex base size
    /// comes from the cross size the item states and the ratio.
    BasisFromCross,
}

/// The limits on the cross size of a flex item that the cross size it states
/// holds in place.
///
/// The flex algorithm carries a `min-*` or `max-*` size of the main axis across
/// the aspect ratio into a limit on the cross size, and clamps the cross size
/// the item states with it. An item that states its cross size keeps it: only
/// the cross size that is `auto` follows the ratio. The limit that would be
/// carried across is reported as the cross size itself, which clamps nothing.
///
/// The cross size an item states is the one it has within the limits it states
/// on the same axis, and the ratio gives the main size from that one: where the
/// item states such limits, `size` is the clamped cross size, which is what is
/// reported as the preferred size and as a held limit.
#[derive(Clone, Copy, Debug, PartialEq)]
#[doc(hidden)]
pub struct HeldCrossSize {
    /// The cross axis of the item.
    pub axis: Axis,
    /// Whether the minimum size of the cross axis is held.
    pub min: bool,
    /// Whether the maximum size of the cross axis is held.
    pub max: bool,
    /// The cross size the item has, when it states limits of its own on the
    /// cross axis that clamp the one it states.
    pub size: Option<f32>,
    /// The minimum size of the main axis reported where the item states none,
    /// instead of the one carried across the ratio from the cross minimum,
    /// which would win over the smaller maximum size of the main axis the item
    /// states: that maximum.
    pub main_min: Option<f32>,
}

/// How a grid parent reads the preferred aspect ratio of an item.
#[derive(Clone, Copy, Debug, Default)]
#[doc(hidden)]
pub enum GridItemRatio {
    /// The preferred aspect ratio of the box.
    #[default]
    Declared,
    /// Leave natural ratio sizing to the replaced item itself. The parent
    /// retains its replaced-element alignment and independent axis bounds.
    Replaced,
    /// Leave ratio transfer and content floors to the item, which resolves
    /// percentage dimensions from its grid-area basis during measurement.
    /// Preserve its resolved alignment when hiding the ratio from the parent,
    /// whose `normal` alignment would otherwise stretch it.
    MeasuredByItem {
        /// The resolved block-axis alignment.
        align_self: crate::values::AlignSelf,
        /// The resolved inline-axis alignment, leaving a normal width to the item.
        justify_self: crate::values::AlignSelf,
    },
}

/// The context in which an algorithm reads a box's style.
#[derive(Clone, Copy, Debug)]
#[doc(hidden)]
pub struct ViewContext {
    /// Geometry conversion independent of writing-mode policy.
    pub bridge_projection: BridgeProjection,
    /// Fully resolved padding captured in the returned geometry.
    pub resolved_padding: Option<raikiri_layout_geometry::Edges<f32>>,
    /// Optional basis for only the returned top and bottom block-item edges.
    pub block_item_basis: Option<f32>,
    /// Containing-block policy for the consuming role.
    pub claims_policy: ClaimsPolicy,
    /// Axes returned by size and edge getters; horizontal preserves physical axes.
    pub layout_wm: WritingMode,
    /// Whether alignment is being queried along the inline axis.
    pub align_axis_is_inline: bool,
    /// Optional replacement basis for percentage padding and border edges.
    pub percent_basis: PercentBasis,
    /// The aspect ratio the view reports for a flex item.
    pub flex_item_ratio: FlexItemRatio,
    /// The limits on the cross size of a flex item that the size it states holds.
    pub held_cross_size: Option<HeldCrossSize>,
    /// Whether a grid item's ratio-dependent sizes are measured by the item itself.
    pub grid_item_ratio: GridItemRatio,
    /// The main axis of a flex item whose automatic minimum size is zero along
    /// it, from size containment along it or as a scroll container: an `auto`
    /// minimum is reported as zero there, as Chromium resolves it.
    pub zero_min_main_axis: Option<Axis>,
    /// The minimum width, in the box `box-sizing` names, reported in place of
    /// an `auto` minimum width: for a grid item, the minimum its ratio carries
    /// over from its `min-height`; for an out-of-flow box, its `max-width`,
    /// where the minimum its ratio carries over from its `min-height` would
    /// exceed it.
    pub carried_min_width: Option<f32>,
    /// Whether an out-of-flow box whose top and bottom insets are both set
    /// takes its width from the height they leave it, through its ratio, and
    /// its height from the width it ends up with, rather than keeping the
    /// height the insets give it: the view then reports no ratio, and reports
    /// an `auto` or `normal` block alignment as `start`, which does not
    /// stretch the box. An explicit `stretch` still stretches its height.
    pub oof_height_follows_width: bool,
    /// The minimum height, in the box `box-sizing` names, reported in place
    /// of an `auto` minimum height: for an out-of-flow box, its `max-height`,
    /// where the minimum its ratio carries over from its `min-width` would
    /// exceed it.
    pub carried_min_height: Option<f32>,
    /// Whether a `max-width` or `max-height` that is `none` is reported as the
    /// largest length instead, `[width, height]`, so that the flex algorithm
    /// carries no maximum of the other axis across the aspect ratio of an item
    /// into that axis: the item applies the limits its ratio carries over
    /// itself.
    pub unbounded_max: [bool; 2],
    /// The least width, in the box `box-sizing` names, that the preferred
    /// aspect ratio of a box gives the height of its padding and border. It
    /// stands for an `auto` minimum width and raises a minimum width stated
    /// as a smaller length.
    pub ratio_edge_min_width: Option<f32>,
}
impl Default for ViewContext {
    fn default() -> Self {
        Self {
            bridge_projection: BridgeProjection::Identity,
            resolved_padding: None,
            block_item_basis: None,
            claims_policy: ClaimsPolicy::Prepared,
            layout_wm: WritingMode::HorizontalTb,
            align_axis_is_inline: false,
            percent_basis: PercentBasis::Taffy,
            flex_item_ratio: FlexItemRatio::Declared,
            held_cross_size: None,
            grid_item_ratio: GridItemRatio::Declared,
            zero_min_main_axis: None,
            carried_min_width: None,
            oof_height_follows_width: false,
            carried_min_height: None,
            unbounded_max: [false; 2],
            ratio_edge_min_width: None,
        }
    }
}
