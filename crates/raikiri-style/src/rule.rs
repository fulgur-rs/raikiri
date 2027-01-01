//! Style rules and declaration parsing shared by stylesheet and inline styles.
//! Nested rules and at-rules are handled by the rule-tree parsers.

use std::fmt;

use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser,
};
use selectors::parser::SelectorList;

use crate::RaikiriSelectorImpl;
use crate::cascade::rollback::{Rollback, rollback_kind};
use crate::consumer::{ConsumerPropertyGrammar, ConsumerPropertyRegistration};
use crate::logical::LogicalSide;
use crate::property::DeclarationContext;
use crate::property::{
    BackgroundShorthand, Border, BorderColor, BorderImageShorthand, BorderStyle, CssPosition,
    CssWideKeyword, CustomProperty, DeferredValue, FlexFlow, FlexShorthand, FontFeatureSettings,
    FontKerning, FontLanguageOverride, FontOpticalSizing, FontShorthand, FontShorthandSize,
    FontVariantEastAsian, FontVariantEmoji, FontVariantLigatures, FontVariantNumeric,
    FontVariantPosition, FontVariationSettings, GapShorthand, GridAreaShorthand, GridAutoFlowValue,
    GridLineShorthand, GridShorthand, Length, LengthOrAuto, MaskShorthand, Outline, OverflowXY,
    PlaceContentShorthand, PlaceItemsShorthand, PlaceSelfShorthand, PropertyKey, PropertyValue,
    Sides, StartEnd, TextBoxShorthand, TextDecorationShorthand, TextEmphasisShorthand,
    consume_deferred_value, initial_grid_auto_track_list, parse_consumer_text_value,
};

/// One property declaration = value + `!important` flag.
///
/// Because `value` is private, external crates cannot construct this through
/// either a struct literal or functional update.
///
/// # Compile-fail check for the absence of a write path
///
/// `value` is crate-private, so external consumers can read it through
/// [`Declaration::value`] but cannot construct or replace it directly. The
/// following fences document that API boundary:
///
/// ```compile_fail
/// use raikiri_style::{CssColor, Declaration, PropertyValue};
///
/// let _ = Declaration {
///     value: PropertyValue::Color(CssColor::BLACK),
///     important: false,
/// };
/// ```
///
/// Construction through functional update (`..base`) is rejected for the same
/// reason (`value` is private).
///
/// Only the third fence below (field assignment after `.clone()`) separately
/// isolates the visibility of `value`:
///
/// ```compile_fail
/// use raikiri_style::{CssColor, Declaration, Origin, PropertyValue, RuleTree};
///
/// let mut tree = RuleTree::empty();
/// tree.add_stylesheet("p { color: red; }", Origin::Author);
/// let base = tree.style_rules()[0].declarations()[0].clone();
///
/// let _ = Declaration {
///     value: PropertyValue::Color(CssColor::BLACK),
///     ..base
/// };
/// ```
///
/// A cloned declaration still cannot replace its private value:
///
/// ```compile_fail
/// use raikiri_style::{CssColor, Origin, PropertyValue, RuleTree};
///
/// let mut tree = RuleTree::empty();
/// tree.add_stylesheet("p { color: red; }", Origin::Author);
/// let mut decl = tree.style_rules()[0].declarations()[0].clone();
/// decl.value = PropertyValue::Color(CssColor::BLACK);
/// ```
///
/// A compiling control keeps this example tied to the public read API:
///
/// ```
/// use raikiri_style::{CssColor, Origin, PropertyValue, RuleTree};
///
/// let mut tree = RuleTree::empty();
/// tree.add_stylesheet("p { color: red; }", Origin::Author);
/// let decl = tree.style_rules()[0].declarations()[0].clone();
/// assert_eq!(
///     decl.value(),
///     &PropertyValue::Color(CssColor {
///         r: 255,
///         g: 0,
///         b: 0,
///         a: 255
///     })
/// );
/// assert!(!decl.important, "`color: red` に `!important` は付かない");
/// let _ = PropertyValue::Color(CssColor::BLACK);
/// ```
///
/// No declaration's key is one expansion replaces (see [`classify`]): the
/// parsers produce a [`ParsedDeclaration`], [`expand_shorthand_into`] turns it
/// into the declarations it stands for, and the cascade's own sources
/// (presentational hints, quirks, the page cascade) build theirs through the
/// same checked constructor.
#[derive(Clone, PartialEq)]
pub struct Declaration {
    /// Resolved property value.
    pub(crate) value: PropertyValue,
    /// `!important` flag (true increases importance).
    pub important: bool,
    /// The cascade slot of `value`, computed once from it.
    pub(crate) key: PropertyKey,
    /// How `value` rolls the cascade back (`revert`, `revert-layer`), computed
    /// once from it.
    pub(crate) rollback: Rollback,
    /// The flow-relative side a margin, padding, inset or intrinsic size
    /// declaration was written for. `value` and `key` hold the physical side
    /// (or, for an intrinsic size, the physical axis) it maps to in
    /// `horizontal-tb` with `direction: ltr`; the cascade moves it to the side
    /// it maps to under the element's own writing mode (see [`crate::logical`]).
    pub(crate) logical: Option<LogicalSide>,
}

// A rule tree holds every declaration of its style rules, and an element
// keeps its own declarations, such as those of its `style` attribute.
const _: () = assert!(
    std::mem::size_of::<Declaration>() <= 80,
    "Declaration grew past 80 bytes: raise the bound together with a cascade memory measurement"
);

impl Declaration {
    /// An expanded declaration of `value`.
    ///
    /// Shorthand expansion and the cascade's own declaration sources call this;
    /// a value whose key [`classify`] calls a shorthand never reaches the
    /// cascade, because it would occupy a slot no longhand reads.
    pub(crate) fn new(value: PropertyValue, important: bool) -> Self {
        let key = value.key();
        debug_assert!(
            !matches!(classify(key), KeyClass::Shorthand { .. }),
            "{key:?} is expanded into longhands and must not be declared as one"
        );
        Self {
            rollback: rollback_kind(&value),
            key,
            value,
            important,
            logical: None,
        }
    }

    /// [`Self::new`] for a declaration written for the flow-relative `side`,
    /// when it has one.
    pub(crate) fn with_side(
        value: PropertyValue,
        important: bool,
        logical: Option<LogicalSide>,
    ) -> Self {
        Self {
            logical,
            ..Self::new(value, important)
        }
    }

    /// Changes the value in place, keeping `key` and `rollback` in step with
    /// it.
    pub(crate) fn update_value(&mut self, update: impl FnOnce(&mut PropertyValue)) {
        update(&mut self.value);
        *self = Self::with_side(
            std::mem::replace(
                &mut self.value,
                PropertyValue::All(CssWideKeyword::RevertLayer),
            ),
            self.important,
            self.logical,
        );
    }

    /// Read-only accessor for the resolved property value.
    pub fn value(&self) -> &PropertyValue {
        &self.value
    }
}

// `key` and `rollback` are functions of `value`, so the declared fields say
// everything. The flow-relative side is shown only when there is one.
impl fmt::Debug for Declaration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("Declaration");
        debug
            .field("value", &self.value)
            .field("important", &self.important);
        if let Some(side) = self.logical {
            debug.field("logical", &side);
        }
        debug.finish()
    }
}

/// A declaration as the parsers produce it, before shorthand expansion.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ParsedDeclaration {
    pub(crate) value: PropertyValue,
    pub(crate) important: bool,
    /// The flow-relative side of a margin, padding, inset, border or
    /// intrinsic size longhand, or of a single-edge border shorthand, whose
    /// `value` the parser stored under its `horizontal-tb`, `ltr` physical
    /// side.
    pub(crate) logical: Option<LogicalSide>,
}

/// How the cascade treats a property key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyClass {
    /// A longhand: one cascade slot.
    Longhand,
    /// A shorthand that expansion replaces with these longhands, in this
    /// order, so it never becomes a cascade slot itself.
    Shorthand { longhands: &'static [PropertyKey] },
    /// A key that is its own cascade slot although it names a shorthand. A
    /// `white-space` keeps a compatibility slot alongside its longhands; a
    /// `text-wrap` or `text-spacing` value stays whole only as a `var()` value,
    /// expanded after substitution (a literal one expands into its longhands,
    /// and `text-wrap`'s slot is also the `text-wrap-mode` longhand's); `all`
    /// carries the `all: revert-layer` marker. A CSS-wide keyword on
    /// `white-space`, `text-wrap` or `text-spacing` expands into the longhands
    /// like a keyword on any shorthand.
    Retained,
}

impl KeyClass {
    /// The longhands a shorthand expands into; none for a cascade slot.
    pub(crate) const fn shorthand_longhands(self) -> &'static [PropertyKey] {
        match self {
            Self::Shorthand { longhands } => longhands,
            Self::Longhand | Self::Retained => &[],
        }
    }
}

/// The [`KeyClass`] of `key`.
///
/// The match has no wildcard arm, so a new [`PropertyKey`] needs an explicit
/// decision here. The longhand lists are also the order in which a deferred
/// (`var()`) shorthand value is expanded.
pub(crate) const fn classify(key: PropertyKey) -> KeyClass {
    use PropertyKey::*;
    let longhands: &'static [PropertyKey] = match key {
        CornerShape => &[
            CornerTopLeftShape,
            CornerTopRightShape,
            CornerBottomRightShape,
            CornerBottomLeftShape,
        ],
        BorderRadius => &[
            BorderRadiusTopLeft,
            BorderRadiusTopRight,
            BorderRadiusBottomRight,
            BorderRadiusBottomLeft,
        ],
        Padding => &[PaddingTop, PaddingRight, PaddingBottom, PaddingLeft],
        Margin => &[MarginTop, MarginRight, MarginBottom, MarginLeft],
        MarginInline => &[MarginLeft, MarginRight],
        MarginBlock => &[MarginTop, MarginBottom],
        Inset => &[Top, Right, Bottom, Left],
        InsetInline => &[Left, Right],
        InsetBlock => &[Top, Bottom],
        PaddingInline => &[PaddingLeft, PaddingRight],
        PaddingBlock => &[PaddingTop, PaddingBottom],
        Border => &[
            BorderTopWidth,
            BorderTopStyle,
            BorderTopColor,
            BorderRightWidth,
            BorderRightStyle,
            BorderRightColor,
            BorderBottomWidth,
            BorderBottomStyle,
            BorderBottomColor,
            BorderLeftWidth,
            BorderLeftStyle,
            BorderLeftColor,
            BorderImageSource,
            BorderImageSlice,
            BorderImageWidth,
            BorderImageOutset,
            BorderImageRepeat,
        ],
        BorderImage => &[
            BorderImageSource,
            BorderImageSlice,
            BorderImageWidth,
            BorderImageOutset,
            BorderImageRepeat,
        ],
        BorderTop => &[BorderTopWidth, BorderTopStyle, BorderTopColor],
        BorderRight => &[BorderRightWidth, BorderRightStyle, BorderRightColor],
        BorderBottom => &[BorderBottomWidth, BorderBottomStyle, BorderBottomColor],
        BorderLeft => &[BorderLeftWidth, BorderLeftStyle, BorderLeftColor],
        BorderStyle => &[
            BorderTopStyle,
            BorderRightStyle,
            BorderBottomStyle,
            BorderLeftStyle,
        ],
        BorderWidth => &[
            BorderTopWidth,
            BorderRightWidth,
            BorderBottomWidth,
            BorderLeftWidth,
        ],
        BorderColor => &[
            BorderTopColor,
            BorderRightColor,
            BorderBottomColor,
            BorderLeftColor,
        ],
        // The flow-relative axis shorthands list the start edge's longhands
        // first, then the end edge's (`border_axis_longhand_side`).
        BorderBlock => &[
            BorderTopWidth,
            BorderTopStyle,
            BorderTopColor,
            BorderBottomWidth,
            BorderBottomStyle,
            BorderBottomColor,
        ],
        BorderInline => &[
            BorderLeftWidth,
            BorderLeftStyle,
            BorderLeftColor,
            BorderRightWidth,
            BorderRightStyle,
            BorderRightColor,
        ],
        BorderBlockWidth => &[BorderTopWidth, BorderBottomWidth],
        BorderBlockStyle => &[BorderTopStyle, BorderBottomStyle],
        BorderBlockColor => &[BorderTopColor, BorderBottomColor],
        BorderInlineWidth => &[BorderLeftWidth, BorderRightWidth],
        BorderInlineStyle => &[BorderLeftStyle, BorderRightStyle],
        BorderInlineColor => &[BorderLeftColor, BorderRightColor],
        ListStyle => &[ListStyleType, ListStylePosition, ListStyleImage],
        Overflow => &[OverflowX, OverflowY],
        TextDecoration => &[
            TextDecorationLine,
            TextDecorationThickness,
            TextDecorationStyle,
            TextDecorationColor,
        ],
        TextEmphasis => &[TextEmphasisStyle, TextEmphasisColor],
        TextBox => &TextBoxShorthand::LONGHANDS,
        Outline => &[OutlineWidth, OutlineStyle, OutlineColor],
        // `font` sets 6 grammar longhands plus 10 reset-only subproperties.
        // `font-variant-caps` is already a grammar longhand; `size` is one
        // key whether absolute or relative.
        Font => &[
            FontStyle,
            FontVariantCaps,
            FontWeight,
            FontSize,
            LineHeight,
            FontFamily,
            FontKerning,
            FontLanguageOverride,
            FontOpticalSizing,
            FontVariantEastAsian,
            FontVariantEmoji,
            FontVariantLigatures,
            FontVariantNumeric,
            FontVariantPosition,
            FontVariationSettings,
            FontFeatureSettings,
        ],
        Flex => &[FlexGrow, FlexShrink, FlexBasis],
        FlexFlow => &[FlexDirection, FlexWrap],
        Columns => &[ColumnWidth, ColumnCount, ColumnHeight],
        ColumnRule => &[ColumnRuleWidth, ColumnRuleStyle, ColumnRuleColor],
        Gap => &[RowGap, ColumnGap],
        ContainIntrinsicSize => &[ContainIntrinsicWidth, ContainIntrinsicHeight],
        PlaceContent => &[AlignContent, JustifyContent],
        GridArea => &[GridRowStart, GridColumnStart, GridRowEnd, GridColumnEnd],
        GridRow => &[GridRowStart, GridRowEnd],
        GridColumn => &[GridColumnStart, GridColumnEnd],
        PlaceItems => &[AlignItems, JustifyItems],
        GridTemplate => &[GridTemplateRows, GridTemplateColumns, GridTemplateAreas],
        PlaceSelf => &[AlignSelf, JustifySelf],
        // `BackgroundShorthand`'s own field order. Each key lands in its own
        // `SpecifiedValues` field, so the order does not affect the result.
        BackgroundPosition => &[BackgroundPositionX, BackgroundPositionY],
        Mask => &MaskShorthand::LONGHANDS,
        Background => &[
            BackgroundColor,
            BackgroundImage,
            BackgroundRepeat,
            BackgroundAttachment,
            BackgroundPositionX,
            BackgroundPositionY,
            BackgroundSize,
            BackgroundClip,
            BackgroundOrigin,
        ],
        Grid => &[
            GridTemplateRows,
            GridTemplateColumns,
            GridTemplateAreas,
            GridAutoRows,
            GridAutoColumns,
            GridAutoFlow,
        ],
        All | WhiteSpace | TextWrap | TextSpacing => return KeyClass::Retained,
        Color
        | BackgroundColor
        | FontFamily
        | FontSize
        | FontWeight
        | LineHeight
        | Display
        | CounterReset
        | CounterIncrement
        | CounterSet
        | Content
        | StringSet
        | Position
        | Top
        | Right
        | Bottom
        | Left
        | TextAlign
        | TextIndent
        | PaddingTop
        | PaddingRight
        | PaddingBottom
        | PaddingLeft
        | MarginTop
        | MarginRight
        | MarginBottom
        | MarginLeft
        | BorderTopWidth
        | BorderRightWidth
        | BorderBottomWidth
        | BorderLeftWidth
        | BorderTopStyle
        | BorderRightStyle
        | BorderBottomStyle
        | BorderLeftStyle
        | BorderTopColor
        | BorderRightColor
        | BorderBottomColor
        | BorderLeftColor
        | Width
        | Height
        | MaxWidth
        | MaxHeight
        | MinWidth
        | MinHeight
        | BoxSizing
        | Direction
        | OverflowX
        | OverflowY
        | TextDecorationLine
        | TextDecorationStyle
        | TextDecorationColor
        | VerticalAlign
        | FontStyle
        | TextTransform
        | Visibility
        | ZIndex
        | WordBreak
        | OverflowWrap
        | LetterSpacing
        | WordSpacing
        | BreakBefore
        | BreakAfter
        | BreakInside
        | Float
        | Clear
        | FlexDirection
        | FlexWrap
        | FlexGrow
        | FlexShrink
        | FlexBasis
        | Order
        | JustifyContent
        | AlignContent
        | AlignItems
        | AlignSelf
        | RowGap
        | ColumnGap
        | Hyphens
        | TabSize
        | FontVariantCaps
        | Quotes
        | TextShadow
        | GridTemplateColumns
        | GridTemplateRows
        | GridTemplateAreas
        | GridAutoColumns
        | GridAutoRows
        | GridAutoFlow
        | GridRowStart
        | GridRowEnd
        | GridColumnStart
        | GridColumnEnd
        | JustifyItems
        | JustifySelf
        | Orphans
        | Widows
        | Custom
        | BorderRadiusTopLeft
        | BorderRadiusTopRight
        | BorderRadiusBottomRight
        | BorderRadiusBottomLeft
        | BoxShadow
        | OutlineWidth
        | OutlineStyle
        | OutlineColor
        | OutlineOffset
        | OverflowClipMargin
        | WritingMode
        | RubyPosition
        | BackgroundRepeat
        | BackgroundAttachment
        | BackgroundClip
        | BackgroundOrigin
        | BackgroundSize
        | BackgroundPositionX
        | BackgroundPositionY
        | BackgroundImage
        | ObjectFit
        | ImageRendering
        | ObjectPosition
        | Opacity
        | Isolation
        | TransformBox
        | ShapeOutside
        | ShapeMargin
        | ShapeImageThreshold
        | CornerTopLeftShape
        | CornerTopRightShape
        | CornerBottomRightShape
        | CornerBottomLeftShape
        | TextBoxTrim
        | TextBoxEdge
        | OffsetPath
        | OffsetDistance
        | OffsetPosition
        | OffsetAnchor
        | OffsetRotate
        | BoxDecorationBreak
        | MixBlendMode
        | BackgroundBlendMode
        | Contain
        | ContainerType
        | WillChange
        | MaskImage
        | MaskPosition
        | MaskSize
        | MaskRepeat
        | MaskOrigin
        | MaskClip
        | MaskComposite
        | MaskMode
        | ClipPath
        | BorderShape
        | InitialLetter
        | Transform
        | Translate
        | Rotate
        | Scale
        | TransformOrigin
        | Filter
        | BackdropFilter
        | LineBreak
        | TextJustify
        | TextAlignAll
        | TextAlignLast
        | TextCombineUpright
        | TextOrientation
        | UnicodeBidi
        | TableLayout
        | BorderCollapse
        | BorderSpacing
        | CaptionSide
        | BorderImageSource
        | BorderImageSlice
        | BorderImageWidth
        | BorderImageOutset
        | BorderImageRepeat
        | EmptyCells
        | TextDecorationSkipInk
        | TextDecorationSkipSpaces
        | TextDecorationThickness
        | TextDecorationInset
        | TextEmphasisPosition
        | TextUnderlinePosition
        | Page
        | ListStyleType
        | ListStylePosition
        | ListStyleImage
        | ColumnCount
        | ColumnWidth
        | MinBlockSize
        | MinInlineSize
        | MaxInlineSize
        | MaxBlockSize
        | ContainIntrinsicWidth
        | ContainIntrinsicHeight
        | TextUnderlineOffset
        | HangingPunctuation
        | TextAutospace
        | WhiteSpaceCollapse
        | TextWrapStyle
        | HyphenateCharacter
        | HyphenateLimitChars
        | TextSpacingTrim
        | WordSpaceTransform
        | TextEmphasisStyle
        | TextEmphasisColor
        | FontKerning
        | FontOpticalSizing
        | FontVariantEmoji
        | FontLanguageOverride
        | FontVariantLigatures
        | FontSynthesis
        | FontVariantPosition
        | FontPalette
        | FontVariantNumeric
        | FontVariantEastAsian
        | FontVariationSettings
        | ColumnFill
        | ColumnHeight
        | ColumnWrap
        | TextGroupAlign
        | Fill
        | Stroke
        | FillOpacity
        | StrokeOpacity
        | StrokeWidth
        | FillRule
        | ClipRule
        | StrokeLinecap
        | StrokeLinejoin
        | StrokeMiterlimit
        | StrokeDasharray
        | StrokeDashoffset
        | SvgX
        | SvgY
        | SvgCx
        | SvgCy
        | SvgR
        | SvgRx
        | SvgRy
        | SvgD
        | ColumnSpan
        | AspectRatio
        | ColumnRuleWidth
        | ColumnRuleStyle
        | ColumnRuleColor
        | FontFeatureSettings
        | InlineSize
        | BlockSize
        | TextOverflow
        | LineClamp
        | WebkitBoxOrient
        | RowRuleWidth
        | RowRuleStyle
        | RowRuleColor
        | ColumnRuleBreak
        | RowRuleBreak
        | ColumnRuleEdgeInsetStart
        | ColumnRuleEdgeInsetEnd
        | ColumnRuleInteriorInsetStart
        | ColumnRuleInteriorInsetEnd
        | RowRuleEdgeInsetStart
        | RowRuleEdgeInsetEnd
        | RowRuleInteriorInsetStart
        | RowRuleInteriorInsetEnd
        | ColumnRuleVisibilityItems
        | RowRuleVisibilityItems
        | RuleOverlap => {
            return KeyClass::Longhand;
        }
        RowRule
        | Rule
        | RuleColor
        | RuleStyle
        | RuleWidth
        | RuleBreak
        | RuleVisibilityItems
        | ColumnRuleEdgeInset
        | ColumnRuleInteriorInset
        | RowRuleEdgeInset
        | RowRuleInteriorInset
        | ColumnRuleInsetStart
        | ColumnRuleInsetEnd
        | RowRuleInsetStart
        | RowRuleInsetEnd
        | ColumnRuleInset
        | RowRuleInset
        | RuleEdgeInset
        | RuleInteriorInset
        | RuleInsetStart
        | RuleInsetEnd
        | RuleInset => crate::property::gap_rule_longhand_keys(key),
    };
    KeyClass::Shorthand { longhands }
}

/// Qualified style rule (`selectors { declarations }`).
///
/// `source_order` is numbered from 0 across a `RuleTree`. It breaks cascade ties
/// (later wins at equal specificity).
/// `origin` is the origin defined in CSS Cascading L4 §6.2. It determines the
/// rank in the cascade tuple (with reversed ordering for `!important`).
/// Future fields (specificity cache / invalidation hint, etc.) can be added
/// without breaking consumers thanks to `#[non_exhaustive]`.
#[non_exhaustive]
pub struct StyleRule {
    /// Parsed selector list. Only type + universal are accepted (others drop at build time).
    pub selectors: SelectorList<RaikiriSelectorImpl>,
    /// This rule's declaration list (excluding invalid declarations).
    pub(crate) declarations: Vec<Declaration>,
    /// Zero-indexed source order across the entire RuleTree.
    pub source_order: u32,
    /// The cascade origin to which this rule belongs.
    pub origin: crate::ruletree::Origin,
    /// Stable layer identity; its precedence depends on the media context.
    pub(crate) layer: Option<crate::layer::LayerId>,
}

impl StyleRule {
    /// Read-only accessor for this rule's declaration list
    /// (excluding invalid declarations).
    ///
    /// # Inaccessibility of the `declarations` field itself
    ///
    /// The `declarations` field is `pub(crate)`; external crates can only use
    /// this accessor. `StyleRule` does not derive `Clone`, so an external crate
    /// cannot obtain an owned `StyleRule` with `.clone()`. Also, `#[non_exhaustive]`
    /// prevents new construction with a struct literal or functional update.
    /// These are independent barriers: an external crate cannot obtain an owned
    /// `StyleRule` through either route. It can only access the `&[Declaration]`
    /// returned by this accessor. No check can meaningfully distinguish a
    /// write path here: no visibility permits writing through `&StyleRule`.
    /// The following instead checks the visibility of the field itself.
    /// Only this accessor is available externally. If the `declarations` field
    /// becomes `pub`, direct access to its name becomes possible and the
    /// compile-fail example below will compile:
    ///
    /// ```compile_fail
    /// use raikiri_style::{Origin, RuleTree};
    ///
    /// let mut tree = RuleTree::empty();
    /// tree.add_stylesheet("p { color: red; }", Origin::Author);
    /// let _ = &tree.style_rules()[0].declarations;
    /// ```
    pub fn declarations(&self) -> &[Declaration] {
        &self.declarations
    }
}

/// [`parse_declaration_block_within`] without consumer-owned properties or a
/// bound.
#[cfg(test)]
pub(crate) fn parse_declaration_block(input: &mut Parser<'_, '_>) -> Vec<Declaration> {
    parse_declaration_block_with_consumer_properties(input, &[])
}

/// [`parse_declaration_block_within`] without a bound.
#[cfg(test)]
pub(crate) fn parse_declaration_block_with_consumer_properties(
    input: &mut Parser<'_, '_>,
    consumer_properties: &[ConsumerPropertyRegistration],
) -> Vec<Declaration> {
    // No block expands to more than `usize::MAX` declarations.
    parse_declaration_block_within(input, consumer_properties, usize::MAX).unwrap_or_default()
}

/// Consume a declaration list to produce `Vec<Declaration>`, with an
/// optional set of consumer-owned property registrations. Silently drop
/// unrecognized property names and invalid values.
///
/// Parsing stops as soon as the expanded declarations number more than
/// `room`: the error is how many there were then, so that a huge block is
/// never expanded in full.
///
/// # Shorthand expansion
///
/// spec CSS Cascading L4 §3 "Shorthand Properties"
/// <https://www.w3.org/TR/css-cascade-4/#shorthand> verbatim: "A shorthand
/// property sets all of its longhand sub-properties, exactly as if expanded
/// in place." Accordingly, [`PropertyValue::Margin`] shorthand declarations
/// expand into four longhand declarations at the exit of this function. This
/// spec-correct expansion enables natural per-side winner selection in the
/// cascade; see the [`expand_shorthand_into`] docs for details.
pub(crate) fn parse_declaration_block_within(
    input: &mut Parser<'_, '_>,
    consumer_properties: &[ConsumerPropertyRegistration],
    room: usize,
) -> Result<Vec<Declaration>, usize> {
    parse_declaration_block_in_context(input, consumer_properties, room, DeclarationContext::Css)
}

pub(crate) fn parse_declaration_block_in_context(
    input: &mut Parser<'_, '_>,
    consumer_properties: &[ConsumerPropertyRegistration],
    room: usize,
    context: DeclarationContext,
) -> Result<Vec<Declaration>, usize> {
    let mut parser = DeclParser {
        consumer_properties,
        drop_viewport_lengths: false,
        context,
    };
    parse_declarations_within(input, &mut parser, room)
}

/// [`parse_declaration_block_within`] for a declaration list in the page
/// context (a margin-box body), which drops every declaration that uses a
/// viewport-percentage length.
///
/// The page context resolves its lengths after the cascade, without a
/// viewport, so such a declaration is treated as invalid, and the cascade
/// falls back to the next candidate, as it does for any unsupported value.
/// Custom properties keep their tokens and are not dropped.
pub(crate) fn parse_page_context_declaration_block(
    input: &mut Parser<'_, '_>,
    room: usize,
) -> Result<Vec<Declaration>, usize> {
    let mut parser = DeclParser {
        consumer_properties: &[],
        drop_viewport_lengths: true,
        context: DeclarationContext::Css,
    };
    parse_declarations_within(input, &mut parser, room)
}

fn parse_declarations_within(
    input: &mut Parser<'_, '_>,
    parser: &mut DeclParser<'_>,
    room: usize,
) -> Result<Vec<Declaration>, usize> {
    let mut out = Vec::new();
    for decl in RuleBodyParser::new(input, parser).flatten() {
        expand_shorthand_into(&decl, |d| out.push(d));
        if out.len() > room {
            return Err(out.len());
        }
    }
    Ok(out)
}

/// Expand a shorthand declaration into the longhand declarations it represents.
///
/// CSS Cascading Level 4 §3 defines a shorthand as setting its longhand
/// sub-properties as if they had been declared in place:
/// <https://www.w3.org/TR/css-cascade-4/#shorthand>.
///
/// The match is exhaustive on [`PropertyValue`]. Non-shorthand variants are
/// listed explicitly instead of using a wildcard, so adding a new variant
/// requires an explicit decision about its expansion here.
#[inline]
pub(crate) fn expand_shorthand_into(d: &ParsedDeclaration, mut push: impl FnMut(Declaration)) {
    let mut push_longhand = |value| push(Declaration::with_side(value, d.important, d.logical));
    match d.value {
        PropertyValue::ListStyle(ref value) => {
            push_longhand(PropertyValue::ListStyleType(value.kind.clone()));
            push_longhand(PropertyValue::ListStylePosition(value.position));
            push_longhand(PropertyValue::ListStyleImage(value.image.clone()));
        }
        PropertyValue::CornerShape(shapes) => {
            let [top_left, top_right, bottom_right, bottom_left] = shapes;
            push_longhand(PropertyValue::CornerTopLeftShape(top_left));
            push_longhand(PropertyValue::CornerTopRightShape(top_right));
            push_longhand(PropertyValue::CornerBottomRightShape(bottom_right));
            push_longhand(PropertyValue::CornerBottomLeftShape(bottom_left));
        }
        PropertyValue::BorderRadius(ref radius) => {
            push_longhand(PropertyValue::BorderRadiusTopLeft(radius.top_left));
            push_longhand(PropertyValue::BorderRadiusTopRight(radius.top_right));
            push_longhand(PropertyValue::BorderRadiusBottomRight(radius.bottom_right));
            push_longhand(PropertyValue::BorderRadiusBottomLeft(radius.bottom_left));
        }
        PropertyValue::BorderRadiusInherit => {
            for (key, property) in [
                (PropertyKey::BorderRadiusTopLeft, "border-top-left-radius"),
                (PropertyKey::BorderRadiusTopRight, "border-top-right-radius"),
                (PropertyKey::BorderRadiusBottomRight, "border-bottom-right-radius"),
                (PropertyKey::BorderRadiusBottomLeft, "border-bottom-left-radius"),
            ] {
                push_longhand(PropertyValue::Deferred(DeferredValue {
                    context: crate::property::DeclarationContext::Css,
                    key,
                    property: property.into(),
                    value: "inherit".into(),
                }));
            }
        }
        PropertyValue::Margin(ref sides) => expand_margin((**sides).clone(), push_longhand),
        PropertyValue::MarginInherit => expand_margin_inherit(push_longhand),
        PropertyValue::Padding(ref sides) => expand_padding((**sides).clone(), push_longhand),
        PropertyValue::MarginInline(ref pair) => {
            expand_margin_inline(pair.clone(), logical_longhand(d.important, &mut push, LogicalAxis::Inline))
        }
        PropertyValue::MarginBlock(ref pair) => {
            expand_margin_block(pair.clone(), logical_longhand(d.important, &mut push, LogicalAxis::Block))
        }
        PropertyValue::Inset(ref sides) => expand_inset((**sides).clone(), push_longhand),
        PropertyValue::InsetInline(ref pair) => {
            expand_inset_inline(pair.clone(), logical_longhand(d.important, &mut push, LogicalAxis::Inline))
        }
        PropertyValue::InsetBlock(ref pair) => {
            expand_inset_block(pair.clone(), logical_longhand(d.important, &mut push, LogicalAxis::Block))
        }
        PropertyValue::PaddingInline(ref pair) => {
            expand_padding_inline(pair.clone(), logical_longhand(d.important, &mut push, LogicalAxis::Inline))
        }
        PropertyValue::PaddingBlock(ref pair) => {
            expand_padding_block(pair.clone(), logical_longhand(d.important, &mut push, LogicalAxis::Block))
        }
        PropertyValue::Border(sides) => expand_border(sides, push_longhand),
        PropertyValue::BorderCssWide(kw) => expand_border_css_wide(kw, push_longhand),
        PropertyValue::BorderImage(ref shorthand) => expand_border_image(shorthand, push_longhand),
        PropertyValue::BorderTop(sides) => expand_border_top(sides, push_longhand),
        PropertyValue::BorderTopCssWide(kw) => expand_border_top_css_wide(kw, push_longhand),
        PropertyValue::BorderRight(sides) => expand_border_right(sides, push_longhand),
        PropertyValue::BorderRightCssWide(kw) => expand_border_right_css_wide(kw, push_longhand),
        PropertyValue::BorderBottom(sides) => expand_border_bottom(sides, push_longhand),
        PropertyValue::BorderBottomCssWide(kw) => expand_border_bottom_css_wide(kw, push_longhand),
        PropertyValue::BorderLeft(sides) => expand_border_left(sides, push_longhand),
        PropertyValue::BorderLeftCssWide(kw) => expand_border_left_css_wide(kw, push_longhand),
        PropertyValue::BorderStyle(sides) => expand_border_style(sides, push_longhand),
        PropertyValue::BorderWidth(sides) => expand_border_width(sides, push_longhand),
        PropertyValue::BorderColor(sides) => expand_border_color(sides, push_longhand),
        PropertyValue::BorderBlock(_)
        | PropertyValue::BorderInline(_)
        | PropertyValue::BorderBlockWidth(_)
        | PropertyValue::BorderBlockStyle(_)
        | PropertyValue::BorderBlockColor(_)
        | PropertyValue::BorderInlineWidth(_)
        | PropertyValue::BorderInlineStyle(_)
        | PropertyValue::BorderInlineColor(_) => {
            expand_border_axis(&d.value, |value, side| {
                push(Declaration::with_side(value, d.important, Some(side)))
            })
        }
        PropertyValue::Overflow(pair) => expand_overflow(pair, push_longhand),
        PropertyValue::TextDecoration(shorthand) => {
            expand_text_decoration(shorthand, push_longhand)
        }
        PropertyValue::TextEmphasis(ref shorthand) => {
            expand_text_emphasis(shorthand, push_longhand)
        }
        PropertyValue::TextBox(shorthand) => {
            push_longhand(PropertyValue::TextBoxTrim(shorthand.trim));
            push_longhand(PropertyValue::TextBoxEdge(shorthand.edge));
        }
        PropertyValue::Outline(outline) => expand_outline(outline, push_longhand),
        PropertyValue::TextWrapShorthand(shorthand) => {
            push_longhand(PropertyValue::TextWrap(shorthand.mode));
            push_longhand(PropertyValue::TextWrapStyle(shorthand.style));
        }
        PropertyValue::TextSpacingShorthand(shorthand) => {
            push_longhand(PropertyValue::TextSpacingTrim(shorthand.trim));
            push_longhand(PropertyValue::TextAutospace(shorthand.autospace));
        }
        // `FontShorthand` owns `family: Arc<Vec<FontFamilyName>>` and is not `Copy`;
        // unlike other shorthand payloads (`Sides<..>` / `FlexShorthand`, etc., all `Copy`),
        // its value cannot be moved. Pass it by reference with a `ref` binding
        // (as for the `Background` arm; see the `GridRow` arm comment).
        PropertyValue::Font(ref shorthand) => expand_font(shorthand, push_longhand),
        PropertyValue::Deferred(ref deferred) => {
            expand_deferred(d, deferred, d.important, push)
        }
        PropertyValue::ContextualShorthand(ref shorthand) => {
            let inner = ParsedDeclaration {
                value: shorthand.value.clone(),
                important: d.important,
                logical: d.logical,
            };
            // Each symbolic color takes its longhand's place in the expansion,
            // so declaration order inside the shorthand is unchanged. The
            // `dyn` callback keeps this recursion to one instantiation.
            let push: &mut dyn FnMut(Declaration) = &mut |declaration: Declaration| {
                push(match shorthand.color(declaration.key) {
                    Some(value) => Declaration::with_side(value, d.important, declaration.logical),
                    None => declaration,
                })
            };
            expand_shorthand_into(&inner, push)
        }
        // No longhand variant exists for expansion: push one declaration unchanged.
        // Do not collapse this into `_` (see "Why there is no wildcard arm (contract)" above).
        // Adding a variant here asserts that it has no expansion target.
        PropertyValue::All(_)
        | PropertyValue::Color(_)
        | PropertyValue::ModernColor(_)
        | PropertyValue::ContextualColor(_)
        | PropertyValue::BackgroundColor(_)
        | PropertyValue::FontFamily(_)
        | PropertyValue::FontSize(_)
        | PropertyValue::FontSizeRelative(_)
        | PropertyValue::FontSizeKeyword(_)
        | PropertyValue::FontSizeCalc(_)
        | PropertyValue::FontWeight(_)
        | PropertyValue::LineHeight(_)
        | PropertyValue::Display(_)
        | PropertyValue::ListStyleType(_)
        | PropertyValue::ListStyleImage(_)
        | PropertyValue::ListStylePosition(_)
        | PropertyValue::CounterReset(_)
        | PropertyValue::CounterIncrement(_)
        | PropertyValue::CounterSet(_)
        | PropertyValue::Content(_)
        | PropertyValue::StringSet(_)
        | PropertyValue::Position(_)
        | PropertyValue::TextAlign(_)
        | PropertyValue::HangingPunctuation(_)
        | PropertyValue::TextAutospace(_)
        | PropertyValue::WordSpaceTransform(_)
        | PropertyValue::TextSpacingTrim(_)
        | PropertyValue::TextIndent(_)
        | PropertyValue::PaddingTop(_)
        | PropertyValue::PaddingRight(_)
        | PropertyValue::PaddingBottom(_)
        | PropertyValue::PaddingLeft(_)
        | PropertyValue::MarginTop(_)
        | PropertyValue::MarginTopInherit
        | PropertyValue::MarginRight(_)
        | PropertyValue::MarginRightInherit
        | PropertyValue::MarginBottom(_)
        | PropertyValue::MarginBottomInherit
        | PropertyValue::MarginLeft(_)
        | PropertyValue::MarginLeftInherit
        | PropertyValue::BorderImageSource(_)
        | PropertyValue::BorderImageSlice(_)
        | PropertyValue::BorderImageWidth(_)
        | PropertyValue::BorderImageOutset(_)
        | PropertyValue::BorderImageRepeat(_)
        | PropertyValue::BorderTopWidth(_)
        | PropertyValue::BorderTopWidthCssWide(_)
        | PropertyValue::BorderRightWidth(_)
        | PropertyValue::BorderRightWidthCssWide(_)
        | PropertyValue::BorderBottomWidth(_)
        | PropertyValue::BorderBottomWidthCssWide(_)
        | PropertyValue::BorderLeftWidth(_)
        | PropertyValue::BorderLeftWidthCssWide(_)
        | PropertyValue::BorderTopStyle(_)
        | PropertyValue::BorderTopStyleCssWide(_)
        | PropertyValue::BorderRightStyle(_)
        | PropertyValue::BorderRightStyleCssWide(_)
        | PropertyValue::BorderBottomStyle(_)
        | PropertyValue::BorderBottomStyleCssWide(_)
        | PropertyValue::BorderLeftStyle(_)
        | PropertyValue::BorderLeftStyleCssWide(_)
        | PropertyValue::BorderTopColor(_)
        | PropertyValue::BorderTopColorCssWide(_)
        | PropertyValue::BorderRightColor(_)
        | PropertyValue::BorderRightColorCssWide(_)
        | PropertyValue::BorderBottomColor(_)
        | PropertyValue::BorderBottomColorCssWide(_)
        | PropertyValue::BorderLeftColor(_)
        | PropertyValue::BorderLeftColorCssWide(_)
        | PropertyValue::Width(_)
        | PropertyValue::Height(_)
        | PropertyValue::MaxWidth(_)
        | PropertyValue::MaxHeight(_)
        | PropertyValue::MinWidth(_)
        | PropertyValue::MinHeight(_)
        | PropertyValue::MinBlockSize(_)
        | PropertyValue::MinInlineSize(_)
        | PropertyValue::MaxInlineSize(_)
        | PropertyValue::MaxBlockSize(_)
        | PropertyValue::InlineSize(_)
        | PropertyValue::BlockSize(_)
        | PropertyValue::Top(_)
        | PropertyValue::Right(_)
        | PropertyValue::Bottom(_)
        | PropertyValue::Left(_)
        | PropertyValue::BoxSizing(_)
        | PropertyValue::Direction(_)
        | PropertyValue::OverflowX(_)
        | PropertyValue::OverflowY(_)
        | PropertyValue::TextDecorationLine(_)
        | PropertyValue::TextDecorationStyle(_)
        | PropertyValue::TextDecorationColor(_)
        | PropertyValue::TextDecorationThickness(_)
        | PropertyValue::TextDecorationSkipInk(_)
        | PropertyValue::TextDecorationSkipSpaces(_)
        | PropertyValue::TextDecorationInset(_)
        | PropertyValue::TextUnderlineOffset(_)
        | PropertyValue::TextEmphasisPosition(_)
        | PropertyValue::TextEmphasisStyle(_)
        | PropertyValue::TextEmphasisColor(_)
        | PropertyValue::TextUnderlinePosition(_)
        | PropertyValue::VerticalAlign(_)
        | PropertyValue::FontStyle(_)
        | PropertyValue::FontKerning(_)
        | PropertyValue::FontOpticalSizing(_)
        | PropertyValue::FontVariantEmoji(_)
        | PropertyValue::FontLanguageOverride(_)
        | PropertyValue::FontVariantLigatures(_)
        | PropertyValue::FontSynthesis(_)
        | PropertyValue::FontVariantPosition(_)
        | PropertyValue::FontPalette(_)
        | PropertyValue::FontVariantNumeric(_)
        | PropertyValue::FontVariantEastAsian(_)
        | PropertyValue::FontVariationSettings(_)
        | PropertyValue::TextTransform(_)
        | PropertyValue::Visibility(_)
        | PropertyValue::ZIndex(_)
        | PropertyValue::WordBreak(_)
        | PropertyValue::OverflowWrap(_)
        | PropertyValue::LetterSpacing(_)
        | PropertyValue::WordSpacing(_)
        | PropertyValue::TabSize(_)
        // break-before / break-after / break-inside (+ legacy shorthand
        // page-break-before / page-break-after / page-break-inside, which
        // parse directly to the same variants — `BreakBetween`/
        // `BreakInside` docs' "legacy shorthand" sections explain why they
        // skip this function's fan-out machinery: each maps to exactly one
        // longhand, not several).
        | PropertyValue::BreakBefore(_)
        | PropertyValue::BreakAfter(_)
        | PropertyValue::BreakInside(_)
        | PropertyValue::Float(_)
        | PropertyValue::Clear(_)
        | PropertyValue::WhiteSpaceCollapse(_)
        | PropertyValue::TextWrap(_)
        | PropertyValue::TextWrapStyle(_)
        | PropertyValue::FlexDirection(_)
        | PropertyValue::FlexWrap(_)
        | PropertyValue::FlexGrow(_)
        | PropertyValue::FlexShrink(_)
        | PropertyValue::FlexBasis(_)
        | PropertyValue::Order(_)
        | PropertyValue::JustifyContent(_)
        | PropertyValue::AlignContent(_)
        | PropertyValue::AlignItems(_)
        | PropertyValue::AlignSelf(_)
        | PropertyValue::RowGap(_)
        | PropertyValue::ColumnGap(_)
        | PropertyValue::ContainIntrinsicWidth(_)
        | PropertyValue::ContainIntrinsicHeight(_)
        // `hyphens` (CSS Text Module Level 3 §5.3) has no shorthand form.
        | PropertyValue::Hyphens(_)
        // `hyphenate-character` / `hyphenate-limit-chars` (CSS Text 4) are
        // standalone properties.
        | PropertyValue::HyphenateCharacter(_)
        | PropertyValue::HyphenateLimitChars(_)
        | PropertyValue::FontVariantCaps(_)
        | PropertyValue::Quotes(_)
        | PropertyValue::QuotesAuto
        | PropertyValue::TextShadow(_)
        | PropertyValue::BorderRadiusTopLeft(_)
        | PropertyValue::BorderRadiusTopRight(_)
        | PropertyValue::BorderRadiusBottomRight(_)
        | PropertyValue::BorderRadiusBottomLeft(_)
        | PropertyValue::BoxShadow(_)
        | PropertyValue::OutlineWidth(_)
        | PropertyValue::OutlineStyle(_)
        | PropertyValue::OutlineColor(_)
        | PropertyValue::OutlineOffset(_)
        | PropertyValue::OverflowClipMargin(_)
        // grid-template-columns/-rows/-areas + grid-auto-columns/-rows/-flow
        // + grid-row-start/-end + grid-column-start/-end: individual properties
        // with no corresponding expansion longhands (CSS Grid Layout Module Level 1
        // §7.2/§7.3/§7.6/§7.7/§8.3).
        | PropertyValue::GridTemplateColumns(_)
        | PropertyValue::GridTemplateRows(_)
        | PropertyValue::GridTemplateAreas(_)
        | PropertyValue::GridAutoColumns(_)
        | PropertyValue::GridAutoRows(_)
        | PropertyValue::GridAutoFlow(_)
        | PropertyValue::GridRowStart(_)
        | PropertyValue::GridRowEnd(_)
        | PropertyValue::GridColumnStart(_)
        | PropertyValue::GridColumnEnd(_)
        // justify-items / justify-self (CSS Box Alignment Module Level 3
        // §7.1/§6.1): likewise have no expansion longhands.
        | PropertyValue::JustifyItems(_)
        | PropertyValue::JustifySelf(_)
        // orphans / widows (CSS Fragmentation Module Level 3 §3.3): likewise have no
        // expansion longhands.
        | PropertyValue::Orphans(_)
        | PropertyValue::CustomProperty(_)
        | PropertyValue::Widows(_)
        // writing-mode (CSS Writing Modes 4 §3.2): likewise has no expansion
        // longhands.
        | PropertyValue::WritingMode(_)
        | PropertyValue::RubyPosition(_)
        // background-repeat / background-attachment / background-clip /
        // background-origin / background-size / background-position-x /
        // background-position-y / background-image (CSS Backgrounds and
        // Borders 3 §2.3-§2.9) — Likewise have no expansion longhands (the
        // `background` shorthand has a separate `PropertyValue::Background`
        // variant, expanded by the `expand_background` arm below).
        | PropertyValue::BackgroundRepeat(_)
        | PropertyValue::BackgroundAttachment(_)
        | PropertyValue::BackgroundClip(_)
        | PropertyValue::BackgroundOrigin(_)
        | PropertyValue::BackgroundSize(_)
        | PropertyValue::BackgroundPositionX(_)
        | PropertyValue::BackgroundPositionY(_)
        | PropertyValue::BackgroundImage(_)
        // object-fit / object-position (CSS Images Module Level 3 §5.1/§5.2)
        // / opacity (CSS Color 4 §3.3): likewise have no expansion longhands
        // (standalone properties without shorthands).
        | PropertyValue::ObjectFit(_)
        | PropertyValue::ImageRendering(_)
        | PropertyValue::ObjectPosition(_)
        | PropertyValue::TransformOrigin(..)
        | PropertyValue::Opacity(_)
        // isolation / mix-blend-mode (CSS Compositing and Blending Level 1
        // §3.4.2/§3.4.1) — same shape as object-fit/opacity above.
        | PropertyValue::Isolation(_)
        | PropertyValue::TransformBox(_)
        | PropertyValue::ShapeOutside(_)
        | PropertyValue::ShapeMargin(_)
        | PropertyValue::ShapeImageThreshold(_)
        | PropertyValue::CornerTopLeftShape(_)
        | PropertyValue::CornerTopRightShape(_)
        | PropertyValue::CornerBottomRightShape(_)
        | PropertyValue::CornerBottomLeftShape(_)
        | PropertyValue::TextBoxTrim(_)
        | PropertyValue::TextBoxEdge(_)
        | PropertyValue::OffsetPath(_)
        | PropertyValue::OffsetDistance(_)
        | PropertyValue::OffsetPosition(_)
        | PropertyValue::OffsetAnchor(_)
        | PropertyValue::OffsetRotate(_)
        | PropertyValue::BoxDecorationBreak(_)
        | PropertyValue::MixBlendMode(_)
        | PropertyValue::BackgroundBlendMode(_)
        | PropertyValue::Contain(_)
        | PropertyValue::ContainerType(_)
        | PropertyValue::WillChange(_)
        // mask-image / clip-path (CSS Masking Level 1 §7.1/§5.1) — same
        // shape as isolation/mix-blend-mode above (`mask`/`mask-border`
        // shorthands stay unimplemented, pre-existing silent drop).
        | PropertyValue::MaskImage(_)
        | PropertyValue::MaskPosition(_)
        | PropertyValue::MaskSize(_)
        | PropertyValue::MaskRepeat(_)
        | PropertyValue::MaskOrigin(_)
        | PropertyValue::MaskClip(_)
        | PropertyValue::MaskComposite(_)
        | PropertyValue::MaskMode(_)
        | PropertyValue::ClipPath(_)
        | PropertyValue::BorderShape(_)
        | PropertyValue::InitialLetter(_)
        // transform (CSS Transforms Level 1 §4) / filter (CSS Filter
        // Effects Level 1 §5) — same shape as mask-image/clip-path above.
        | PropertyValue::Transform(_)
        | PropertyValue::Translate(_)
        | PropertyValue::Rotate(_)
        | PropertyValue::Scale(_)
        | PropertyValue::Filter(_)
        | PropertyValue::BackdropFilter(_)
        | PropertyValue::TableLayout(_)
        | PropertyValue::TextOverflow(_)
        | PropertyValue::LineClamp(_)
        | PropertyValue::WebkitBoxOrient(_)
        | PropertyValue::RowRuleWidth(_)
        | PropertyValue::RowRuleStyle(_)
        | PropertyValue::RowRuleColor(_)
        | PropertyValue::ColumnRuleBreak(_)
        | PropertyValue::RowRuleBreak(_)
        | PropertyValue::GapRuleInset(..)
        | PropertyValue::GapRuleList(_)
        | PropertyValue::ColumnRuleVisibilityItems(_)
        | PropertyValue::RowRuleVisibilityItems(_)
        | PropertyValue::RuleOverlap(_)
        | PropertyValue::BorderCollapse(_)
        | PropertyValue::BorderSpacing(_)
        | PropertyValue::CaptionSide(_)
        | PropertyValue::EmptyCells(_)
        | PropertyValue::LineBreak(_)
        | PropertyValue::TextJustify(_)
        | PropertyValue::TextAlignAll(_)
        | PropertyValue::TextAlignLast(_) | PropertyValue::TextCombineUpright(_) | PropertyValue::TextOrientation(_) | PropertyValue::UnicodeBidi(_) | PropertyValue::Page(_)
        | PropertyValue::ColumnCount(_)
        | PropertyValue::ColumnWidth(_)
        | PropertyValue::ColumnFill(_)
        | PropertyValue::ColumnHeight(_)
        | PropertyValue::ColumnWrap(_)
        | PropertyValue::TextGroupAlign(_)
        | PropertyValue::Fill(_)
        | PropertyValue::Stroke(_)
        | PropertyValue::FillOpacity(_)
        | PropertyValue::StrokeOpacity(_)
        | PropertyValue::StrokeWidth(_)
        | PropertyValue::FillRule(_)
        | PropertyValue::ClipRule(_)
        | PropertyValue::StrokeLinecap(_)
        | PropertyValue::StrokeLinejoin(_)
        | PropertyValue::StrokeMiterlimit(_)
        | PropertyValue::StrokeDasharray(_)
        | PropertyValue::StrokeDashoffset(_)
        | PropertyValue::SvgX(_)
        | PropertyValue::SvgY(_)
        | PropertyValue::SvgCx(_)
        | PropertyValue::SvgCy(_)
        | PropertyValue::SvgR(_)
        | PropertyValue::SvgRx(_)
        | PropertyValue::SvgRy(_)
        | PropertyValue::SvgD(_)
        | PropertyValue::ColumnSpan(_)
        | PropertyValue::AspectRatio(_)
        | PropertyValue::ColumnRuleWidth(_)
        | PropertyValue::ColumnRuleStyle(_)
        | PropertyValue::ColumnRuleColor(_)
        | PropertyValue::FontFeatureSettings(_) => expand_none(d, push),
        PropertyValue::GapRuleShorthand(ref shorthand) => {
            for longhand in shorthand.longhands.iter() {
                push_longhand(longhand.clone());
            }
        }
        PropertyValue::ColumnRule(rule) => {
            push_longhand(PropertyValue::ColumnRuleWidth(rule.width));
            push_longhand(PropertyValue::ColumnRuleStyle(rule.style));
            push_longhand(PropertyValue::ColumnRuleColor(rule.color));
        }
        PropertyValue::WhiteSpace(keyword) => {
            // Keep the legacy slot for computed values and deferred shorthands,
            // but give every origin/layer real longhands to roll back to.
            push_longhand(PropertyValue::WhiteSpace(keyword));
            if let Some((collapse, wrap)) = keyword.collapse_and_wrap() {
                push_longhand(PropertyValue::WhiteSpaceCollapse(collapse));
                push_longhand(PropertyValue::TextWrap(wrap));
            }
        }
        PropertyValue::Columns(shorthand) => {
            push_longhand(PropertyValue::ColumnWidth(shorthand.width));
            push_longhand(PropertyValue::ColumnCount(shorthand.count));
            push_longhand(PropertyValue::ColumnHeight(shorthand.height));
        }
        PropertyValue::Flex(f) => expand_flex(f, push_longhand),
        PropertyValue::FlexFlow(f) => expand_flex_flow(f, push_longhand),
        PropertyValue::Gap(g) => expand_gap(g, push_longhand),
        PropertyValue::ContainIntrinsicSize(s) => {
            push_longhand(PropertyValue::ContainIntrinsicWidth(s.width));
            push_longhand(PropertyValue::ContainIntrinsicHeight(s.height));
        }
        PropertyValue::PlaceContent(p) => expand_place_content(p, push_longhand),
        // `GridLineShorthand` contains `SmolStr` and is not `Copy`. Unlike other
        // shorthand payload (`Sides<..>` / `FlexShorthand` / `GapShorthand`
        // payloads (all `Copy`), its value cannot be moved out of `d.value` (accessed
        // through `&ParsedDeclaration`), so pass it by reference with a `ref` binding
        // to `expand_grid_row` / `expand_grid_column`
        // (see the `expand_grid_row` docs).
        PropertyValue::GridArea(ref shorthand) => expand_grid_area(shorthand, push_longhand),
        PropertyValue::GridRow(ref shorthand) => expand_grid_row(shorthand, push_longhand),
        PropertyValue::GridColumn(ref shorthand) => expand_grid_column(shorthand, push_longhand),
        PropertyValue::PlaceItems(p) => expand_place_items(p, push_longhand),
        PropertyValue::GridTemplate(ref t) => expand_grid_template(t, push_longhand),
        PropertyValue::Grid(ref g) => expand_grid(g, push_longhand),
        PropertyValue::PlaceSelf(p) => expand_place_self(p, push_longhand),
        PropertyValue::BackgroundPosition(ref positions) => {
            expand_background_position(positions, push_longhand)
        }
        // `BackgroundShorthand` holds its layers in a boxed slice, which is
        // not `Copy` — same reason `GridLineShorthand`
        // needs `ref` binding here (`GridRow` arm's comment above), not the
        // `Sides<..>`/`FlexShorthand`/`GapShorthand` by-value pattern the
        // other shorthand arms use.
        PropertyValue::Background(ref shorthand) => expand_background(shorthand, push_longhand),
        PropertyValue::Mask(ref shorthand) => expand_mask(shorthand, push_longhand),
    }
}

/// Shared path for non-shorthands. Split from `expand_shorthand_into` to minimize
/// code size on the hot path (versus the per-family helpers below).
#[inline(always)]
fn expand_none(d: &ParsedDeclaration, mut push: impl FnMut(Declaration)) {
    push(Declaration::with_side(
        d.value.clone(),
        d.important,
        d.logical,
    ));
}

/// The longhands, with their property names, that a CSS-wide keyword on a
/// [`KeyClass::Retained`] shorthand stands for, or `None` for a value that
/// stays whole: a `var()` value, `all`, `text-wrap-mode`, which has the key
/// of `text-wrap`. All CSS-wide keywords on `white-space` use the same
/// three slots as its literal values, including origin and layer rollback.
pub(crate) fn retained_keyword_longhands(
    deferred: &DeferredValue,
) -> Option<&'static [(PropertyKey, &'static str)]> {
    if !matches!(
        deferred.key,
        PropertyKey::WhiteSpace | PropertyKey::TextWrap | PropertyKey::TextSpacing
    ) {
        return None;
    }
    deferred.css_wide_keyword()?;
    Some(match (deferred.key, deferred.property.as_str()) {
        (PropertyKey::WhiteSpace, _) => {
            // The legacy slot comes first so that the longhands, which settle
            // each half, are the later declarations; it keeps the computed
            // `white-space` in step.
            &[
                (PropertyKey::WhiteSpace, "white-space"),
                (PropertyKey::WhiteSpaceCollapse, "white-space-collapse"),
                (PropertyKey::TextWrap, "text-wrap-mode"),
            ]
        }
        (PropertyKey::TextWrap, property) if property != "text-wrap-mode" => &[
            (PropertyKey::TextWrap, "text-wrap-mode"),
            (PropertyKey::TextWrapStyle, "text-wrap-style"),
        ],
        (PropertyKey::TextSpacing, _) => &[
            (PropertyKey::TextSpacingTrim, "text-spacing-trim"),
            (PropertyKey::TextAutospace, "text-autospace"),
        ],
        _ => return None,
    })
}

/// A deferred shorthand still expands before per-key cascade winner selection.
/// The raw value is cloned once per longhand and re-parsed only after the
/// winning longhand has been selected, preserving shorthand/longhand order.
/// A deferred longhand, and a `var()` value of a shorthand the cascade keeps
/// in shorthand form ([`KeyClass::Retained`]), stays one declaration; a
/// CSS-wide keyword on such a shorthand expands like any other. Deferred
/// `white-space` also expands, preserving the source property for substitution.
#[inline(never)]
fn expand_deferred(
    d: &ParsedDeclaration,
    deferred: &DeferredValue,
    important: bool,
    mut push: impl FnMut(Declaration),
) {
    if let Some(longhands) = retained_keyword_longhands(deferred) {
        for &(key, property) in longhands {
            let mut value = deferred.clone();
            value.key = key;
            value.property = property.into();
            push(Declaration::with_side(
                PropertyValue::Deferred(value),
                important,
                None,
            ));
        }
        return;
    }
    if deferred.key == PropertyKey::WhiteSpace {
        // Preserve the source property until substitution, then project each
        // winning longhand independently, including invalid and CSS-wide values.
        for key in [
            PropertyKey::WhiteSpace,
            PropertyKey::WhiteSpaceCollapse,
            PropertyKey::TextWrap,
        ] {
            let mut value = deferred.clone();
            value.key = key;
            push(Declaration::with_side(
                PropertyValue::Deferred(value),
                important,
                None,
            ));
        }
        return;
    }
    let KeyClass::Shorthand { longhands } = classify(deferred.key) else {
        return expand_none(d, push);
    };
    if let Some(keyword) = deferred.css_wide_keyword()
        && matches!(
            deferred.key,
            PropertyKey::BorderColor
                | PropertyKey::BorderStyle
                | PropertyKey::BorderWidth
                | PropertyKey::BorderBlock
                | PropertyKey::BorderInline
                | PropertyKey::BorderBlockWidth
                | PropertyKey::BorderBlockStyle
                | PropertyKey::BorderBlockColor
                | PropertyKey::BorderInlineWidth
                | PropertyKey::BorderInlineStyle
                | PropertyKey::BorderInlineColor
        )
    {
        // The sides carry the keyword in variants of their own; those of a
        // flow-relative shorthand keep their flow-relative sides.
        for &longhand in longhands {
            if let Some(value) = border_side_css_wide(longhand, keyword) {
                let side = border_axis_longhand_side(deferred.key, longhand);
                push(Declaration::with_side(value, important, side));
            }
        }
        return;
    }
    let sides = match deferred.key {
        PropertyKey::MarginInline | PropertyKey::PaddingInline | PropertyKey::InsetInline => {
            [Some(LogicalSide::InlineStart), Some(LogicalSide::InlineEnd)]
        }
        PropertyKey::MarginBlock | PropertyKey::PaddingBlock | PropertyKey::InsetBlock => {
            [Some(LogicalSide::BlockStart), Some(LogicalSide::BlockEnd)]
        }
        _ => [None, None],
    };
    for (index, key) in longhands.iter().enumerate() {
        let mut value = deferred.clone();
        value.key = *key;
        // A single-edge border shorthand written for a flow-relative edge
        // (`border-block-start`) gives its side to every longhand.
        let side = sides
            .get(index)
            .copied()
            .flatten()
            .or_else(|| border_axis_longhand_side(deferred.key, *key))
            .or(d.logical);
        push(Declaration::with_side(
            PropertyValue::Deferred(value),
            important,
            side,
        ));
    }
}

/// The variant that carries a CSS-wide `keyword` for `longhand`, one of the
/// per-side longhands of `border-color`, `border-style` and `border-width`,
/// which keep the keyword in variants of their own rather than as cascade
/// markers; `None` for any other key.
pub(crate) fn border_side_css_wide(
    longhand: PropertyKey,
    keyword: CssWideKeyword,
) -> Option<PropertyValue> {
    use PropertyKey as K;
    use PropertyValue as V;
    Some(match longhand {
        K::BorderTopColor => V::BorderTopColorCssWide(keyword),
        K::BorderRightColor => V::BorderRightColorCssWide(keyword),
        K::BorderBottomColor => V::BorderBottomColorCssWide(keyword),
        K::BorderLeftColor => V::BorderLeftColorCssWide(keyword),
        K::BorderTopStyle => V::BorderTopStyleCssWide(keyword),
        K::BorderRightStyle => V::BorderRightStyleCssWide(keyword),
        K::BorderBottomStyle => V::BorderBottomStyleCssWide(keyword),
        K::BorderLeftStyle => V::BorderLeftStyleCssWide(keyword),
        K::BorderTopWidth => V::BorderTopWidthCssWide(keyword),
        K::BorderRightWidth => V::BorderRightWidthCssWide(keyword),
        K::BorderBottomWidth => V::BorderBottomWidthCssWide(keyword),
        K::BorderLeftWidth => V::BorderLeftWidthCssWide(keyword),
        _ => return None,
    })
}

/// Cold helper that expands the `margin` shorthand into four longhands.
#[inline(never)]
pub(crate) fn expand_margin(sides: Sides<LengthOrAuto>, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::MarginTop(sides.top));
    push(PropertyValue::MarginRight(sides.right));
    push(PropertyValue::MarginBottom(sides.bottom));
    push(PropertyValue::MarginLeft(sides.left));
}

/// Page-context `margin: inherit` shorthand marker expansion.
#[inline(never)]
pub(crate) fn expand_margin_inherit(mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::MarginTopInherit);
    push(PropertyValue::MarginRightInherit);
    push(PropertyValue::MarginBottomInherit);
    push(PropertyValue::MarginLeftInherit);
}

/// Cold helper that expands the `padding` shorthand into four longhands.
#[inline(never)]
pub(crate) fn expand_padding(
    sides: Sides<crate::property::PaddingValue>,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::PaddingTop(sides.top));
    push(PropertyValue::PaddingRight(sides.right));
    push(PropertyValue::PaddingBottom(sides.bottom));
    push(PropertyValue::PaddingLeft(sides.left));
}

/// The axis of a flow-relative two-value shorthand.
#[derive(Clone, Copy)]
enum LogicalAxis {
    Inline,
    Block,
}

/// A longhand sink for the expansion of a flow-relative two-value shorthand:
/// the first longhand pushed is the axis's start side and the second its end
/// side, and each is tagged with that side.
fn logical_longhand(
    important: bool,
    mut push: impl FnMut(Declaration),
    axis: LogicalAxis,
) -> impl FnMut(PropertyValue) {
    let (start, end) = match axis {
        LogicalAxis::Inline => (LogicalSide::InlineStart, LogicalSide::InlineEnd),
        LogicalAxis::Block => (LogicalSide::BlockStart, LogicalSide::BlockEnd),
    };
    let mut sides = [start, end].into_iter();
    move |value| push(Declaration::with_side(value, important, sides.next()))
}

/// The flow-relative side of `longhand` in the expansion of the flow-relative
/// border shorthand `shorthand` (`border-block`, `border-inline-width`, ...):
/// the longhands are those of the `horizontal-tb`, `ltr` edges, so a top or
/// left one is the axis's start and a bottom or right one its end. `None`
/// for any other shorthand.
fn border_axis_longhand_side(shorthand: PropertyKey, longhand: PropertyKey) -> Option<LogicalSide> {
    use PropertyKey as K;
    let block = match shorthand {
        K::BorderBlock | K::BorderBlockWidth | K::BorderBlockStyle | K::BorderBlockColor => true,
        K::BorderInline | K::BorderInlineWidth | K::BorderInlineStyle | K::BorderInlineColor => {
            false
        }
        _ => return None,
    };
    let start = matches!(
        longhand,
        K::BorderTopWidth
            | K::BorderTopStyle
            | K::BorderTopColor
            | K::BorderLeftWidth
            | K::BorderLeftStyle
            | K::BorderLeftColor
    );
    Some(match (block, start) {
        (true, true) => LogicalSide::BlockStart,
        (true, false) => LogicalSide::BlockEnd,
        (false, true) => LogicalSide::InlineStart,
        (false, false) => LogicalSide::InlineEnd,
    })
}

/// Expand a flow-relative border shorthand of one axis into the longhands of
/// the edges the axis has in `horizontal-tb` with `direction: ltr`, each with
/// the flow-relative side the cascade maps it by ([`border_axis_longhand_side`]).
/// Only the parts the shorthand names are pushed ([`classify`]): all three
/// for `border-block` and `border-inline`, one for the `-width`, `-style` and
/// `-color` forms.
#[inline(never)]
pub(crate) fn expand_border_axis(
    value: &PropertyValue,
    mut push: impl FnMut(PropertyValue, LogicalSide),
) {
    use PropertyKey as K;
    use PropertyValue as V;
    let (V::BorderBlock(sides)
    | V::BorderInline(sides)
    | V::BorderBlockWidth(sides)
    | V::BorderBlockStyle(sides)
    | V::BorderBlockColor(sides)
    | V::BorderInlineWidth(sides)
    | V::BorderInlineStyle(sides)
    | V::BorderInlineColor(sides)) = value
    else {
        return;
    };
    let key = value.key();
    // Every longhand of these shorthands has a side.
    let longhands = classify(key).shorthand_longhands();
    for &longhand in longhands {
        let side = border_axis_longhand_side(key, longhand).unwrap_or(LogicalSide::InlineEnd);
        let edge = match side {
            LogicalSide::BlockStart | LogicalSide::InlineStart => sides.start,
            LogicalSide::BlockEnd | LogicalSide::InlineEnd => sides.end,
        };
        let value = match longhand {
            K::BorderTopWidth => V::BorderTopWidth(edge.width),
            K::BorderTopStyle => V::BorderTopStyle(edge.style),
            K::BorderTopColor => V::BorderTopColor(edge.color),
            K::BorderBottomWidth => V::BorderBottomWidth(edge.width),
            K::BorderBottomStyle => V::BorderBottomStyle(edge.style),
            K::BorderBottomColor => V::BorderBottomColor(edge.color),
            K::BorderLeftWidth => V::BorderLeftWidth(edge.width),
            K::BorderLeftStyle => V::BorderLeftStyle(edge.style),
            K::BorderLeftColor => V::BorderLeftColor(edge.color),
            K::BorderRightWidth => V::BorderRightWidth(edge.width),
            K::BorderRightStyle => V::BorderRightStyle(edge.style),
            _ => V::BorderRightColor(edge.color),
        };
        push(value, side);
    }
}

/// Cold helper expanding `margin-inline` into two longhands, `margin-left`/
/// `margin-right`. Follows the margin/padding/overflow shorthand pattern
/// (two values require only two pushes).
///
/// The longhands are the `horizontal-tb`, `ltr` sides; the caller tags them
/// with their flow-relative sides, which the cascade maps (see the
/// "Physical mapping" section of the
/// [`crate::property::PropertyValue::PaddingInline`] docs).
#[inline(never)]
pub(crate) fn expand_margin_inline(
    pair: StartEnd<LengthOrAuto>,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::MarginLeft(pair.start));
    push(PropertyValue::MarginRight(pair.end));
}

/// Cold helper expanding `margin-block` into two longhands, `margin-top`/
/// `margin-bottom`: the block-axis sibling of [`expand_margin_inline`].
#[inline(never)]
pub(crate) fn expand_margin_block(
    pair: StartEnd<LengthOrAuto>,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::MarginTop(pair.start));
    push(PropertyValue::MarginBottom(pair.end));
}

/// Cold helper that expands the `inset` shorthand into the four offset longhands.
#[inline(never)]
pub(crate) fn expand_inset(sides: Sides<LengthOrAuto>, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::Top(sides.top));
    push(PropertyValue::Right(sides.right));
    push(PropertyValue::Bottom(sides.bottom));
    push(PropertyValue::Left(sides.left));
}

/// Cold helper expanding `inset-inline` into two longhands, `left`/`right`: the offset sibling of
/// [`expand_margin_inline`]. The caller tags them with their flow-relative sides, which the
/// cascade maps.
#[inline(never)]
pub(crate) fn expand_inset_inline(
    pair: StartEnd<LengthOrAuto>,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::Left(pair.start));
    push(PropertyValue::Right(pair.end));
}

/// Cold helper expanding `inset-block` into two longhands, `top`/`bottom`: the block-axis sibling of
/// [`expand_inset_inline`].
#[inline(never)]
pub(crate) fn expand_inset_block(
    pair: StartEnd<LengthOrAuto>,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::Top(pair.start));
    push(PropertyValue::Bottom(pair.end));
}

/// Cold helper expanding `padding-inline` into two longhands, `padding-left`/
/// `padding-right`: the padding sibling of [`expand_margin_inline`].
/// sibling.
#[inline(never)]
pub(crate) fn expand_padding_inline(
    pair: StartEnd<crate::property::PaddingValue>,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::PaddingLeft(pair.start));
    push(PropertyValue::PaddingRight(pair.end));
}

/// Cold helper expanding `padding-block` into two longhands, `padding-top`/
/// `padding-bottom`: the padding sibling of [`expand_margin_block`].
/// sibling.
#[inline(never)]
pub(crate) fn expand_padding_block(
    pair: StartEnd<crate::property::PaddingValue>,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::PaddingTop(pair.start));
    push(PropertyValue::PaddingBottom(pair.end));
}

/// `border` shorthand (CSS Backgrounds 3 §3.4 "Border Shorthand Properties"
/// <https://www.w3.org/TR/css-backgrounds-3/#border-shorthands>) into 12 longhands
/// (four sides × three sub-properties: width / style / color).
/// Follows the margin / padding shorthand pattern.
/// The spec's `border` grammar applies to all four sides (`Sides::all(border)`),
/// but writing per-side longhands at cascade time makes overrides such as
/// `border: 1px solid red; border-top-color: blue;` resolve per side
/// deterministically.
#[inline(never)]
pub(crate) fn expand_border(sides: Sides<Border>, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::BorderTopWidth(sides.top.width));
    push(PropertyValue::BorderTopStyle(sides.top.style));
    push(PropertyValue::BorderTopColor(sides.top.color));
    push(PropertyValue::BorderRightWidth(sides.right.width));
    push(PropertyValue::BorderRightStyle(sides.right.style));
    push(PropertyValue::BorderRightColor(sides.right.color));
    push(PropertyValue::BorderBottomWidth(sides.bottom.width));
    push(PropertyValue::BorderBottomStyle(sides.bottom.style));
    push(PropertyValue::BorderBottomColor(sides.bottom.color));
    push(PropertyValue::BorderLeftWidth(sides.left.width));
    push(PropertyValue::BorderLeftStyle(sides.left.style));
    push(PropertyValue::BorderLeftColor(sides.left.color));
    // CSS Backgrounds 3 §3.4: "The border shorthand also resets border-image
    // to its initial value."
    expand_border_image(&BorderImageShorthand::initial(), push);
}

/// Expand `border-image` into its five longhands (CSS Backgrounds 3 §6.7).
#[inline(never)]
pub(crate) fn expand_border_image(
    shorthand: &BorderImageShorthand,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::BorderImageSource(shorthand.source.clone()));
    push(PropertyValue::BorderImageSlice(shorthand.slice));
    push(PropertyValue::BorderImageWidth(Box::new(shorthand.width)));
    push(PropertyValue::BorderImageOutset(shorthand.outset));
    push(PropertyValue::BorderImageRepeat(shorthand.repeat));
}

/// Expand `border-top: <line-width> || <line-style> || <color>` into three
/// top-side longhands.
///
/// CSS Backgrounds 3 §3.4 <https://www.w3.org/TR/css-backgrounds-3/#border-shorthands>
/// defines the single-side shorthand as setting its three sub-properties as if
/// expanded in place (see [`expand_shorthand_into`]). Order is width, style, color —
/// the per-side order [`expand_border`] uses — so declaration ordering is preserved
/// and later longhands in the same block win per CSS Cascading 4 §6.1 order of appearance.
#[inline(never)]
pub(crate) fn expand_border_top(border: Border, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::BorderTopWidth(border.width));
    push(PropertyValue::BorderTopStyle(border.style));
    push(PropertyValue::BorderTopColor(border.color));
}

/// Expand `border-right: <line-width> || <line-style> || <color>` into three
/// right-side longhands.
///
/// CSS Backgrounds 3 §3.4 <https://www.w3.org/TR/css-backgrounds-3/#border-shorthands>
/// defines the single-side shorthand as setting its three sub-properties as if
/// expanded in place (see [`expand_shorthand_into`]). Order is width, style, color —
/// the per-side order [`expand_border`] uses — so declaration ordering is preserved
/// and later longhands in the same block win per CSS Cascading 4 §6.1 order of appearance.
#[inline(never)]
pub(crate) fn expand_border_right(border: Border, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::BorderRightWidth(border.width));
    push(PropertyValue::BorderRightStyle(border.style));
    push(PropertyValue::BorderRightColor(border.color));
}

/// Expand `border-bottom: <line-width> || <line-style> || <color>` into three
/// bottom-side longhands.
///
/// CSS Backgrounds 3 §3.4 <https://www.w3.org/TR/css-backgrounds-3/#border-shorthands>
/// defines the single-side shorthand as setting its three sub-properties as if
/// expanded in place (see [`expand_shorthand_into`]). Order is width, style, color —
/// the per-side order [`expand_border`] uses — so declaration ordering is preserved
/// and later longhands in the same block win per CSS Cascading 4 §6.1 order of appearance.
#[inline(never)]
pub(crate) fn expand_border_bottom(border: Border, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::BorderBottomWidth(border.width));
    push(PropertyValue::BorderBottomStyle(border.style));
    push(PropertyValue::BorderBottomColor(border.color));
}

/// Expand `border-left: <line-width> || <line-style> || <color>` into three
/// left-side longhands.
///
/// CSS Backgrounds 3 §3.4 <https://www.w3.org/TR/css-backgrounds-3/#border-shorthands>
/// defines the single-side shorthand as setting its three sub-properties as if
/// expanded in place (see [`expand_shorthand_into`]). Order is width, style, color —
/// the per-side order [`expand_border`] uses — so declaration ordering is preserved
/// and later longhands in the same block win per CSS Cascading 4 §6.1 order of appearance.
#[inline(never)]
pub(crate) fn expand_border_left(border: Border, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::BorderLeftWidth(border.width));
    push(PropertyValue::BorderLeftStyle(border.style));
    push(PropertyValue::BorderLeftColor(border.color));
}

/// Expand `border: <css-wide-keyword>` into twelve longhand CSS-wide markers.
///
/// CSS Cascading 4 §3 requires a shorthand with a CSS-wide keyword to set every
/// longhand to that keyword as if expanded in place. Order matches [`expand_border`]
/// so per-side, per-sub-property winners resolve deterministically.
#[inline(never)]
pub(crate) fn expand_border_css_wide(
    kw: crate::property::CssWideKeyword,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::BorderTopWidthCssWide(kw));
    push(PropertyValue::BorderTopStyleCssWide(kw));
    push(PropertyValue::BorderTopColorCssWide(kw));
    push(PropertyValue::BorderRightWidthCssWide(kw));
    push(PropertyValue::BorderRightStyleCssWide(kw));
    push(PropertyValue::BorderRightColorCssWide(kw));
    push(PropertyValue::BorderBottomWidthCssWide(kw));
    push(PropertyValue::BorderBottomStyleCssWide(kw));
    push(PropertyValue::BorderBottomColorCssWide(kw));
    push(PropertyValue::BorderLeftWidthCssWide(kw));
    push(PropertyValue::BorderLeftStyleCssWide(kw));
    push(PropertyValue::BorderLeftColorCssWide(kw));
    // The reset-only border-image longhands take the same keyword.
    for (key, property) in [
        (PropertyKey::BorderImageSource, "border-image-source"),
        (PropertyKey::BorderImageSlice, "border-image-slice"),
        (PropertyKey::BorderImageWidth, "border-image-width"),
        (PropertyKey::BorderImageOutset, "border-image-outset"),
        (PropertyKey::BorderImageRepeat, "border-image-repeat"),
    ] {
        push(PropertyValue::Deferred(DeferredValue {
            context: crate::property::DeclarationContext::Css,
            key,
            property: property.into(),
            value: kw.as_css_str().into(),
        }));
    }
}

/// Expand `border-top: <css-wide-keyword>` into three top-side longhand CSS-wide
/// markers (see [`expand_border_top`] for ordering).
#[inline(never)]
pub(crate) fn expand_border_top_css_wide(
    kw: crate::property::CssWideKeyword,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::BorderTopWidthCssWide(kw));
    push(PropertyValue::BorderTopStyleCssWide(kw));
    push(PropertyValue::BorderTopColorCssWide(kw));
}

/// Expand `border-right: <css-wide-keyword>` into three right-side longhand CSS-wide
/// markers (see [`expand_border_right`] for ordering).
#[inline(never)]
pub(crate) fn expand_border_right_css_wide(
    kw: crate::property::CssWideKeyword,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::BorderRightWidthCssWide(kw));
    push(PropertyValue::BorderRightStyleCssWide(kw));
    push(PropertyValue::BorderRightColorCssWide(kw));
}

/// Expand `border-bottom: <css-wide-keyword>` into three bottom-side longhand CSS-wide
/// markers (see [`expand_border_bottom`] for ordering).
#[inline(never)]
pub(crate) fn expand_border_bottom_css_wide(
    kw: crate::property::CssWideKeyword,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::BorderBottomWidthCssWide(kw));
    push(PropertyValue::BorderBottomStyleCssWide(kw));
    push(PropertyValue::BorderBottomColorCssWide(kw));
}

/// Expand `border-left: <css-wide-keyword>` into three left-side longhand CSS-wide
/// markers (see [`expand_border_left`] for ordering).
#[inline(never)]
pub(crate) fn expand_border_left_css_wide(
    kw: crate::property::CssWideKeyword,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::BorderLeftWidthCssWide(kw));
    push(PropertyValue::BorderLeftStyleCssWide(kw));
    push(PropertyValue::BorderLeftColorCssWide(kw));
}

/// Cold helper expanding `border-style` into four longhands (`border-*-style`);
/// follows the margin/padding/border shorthand pattern.
#[inline(never)]
pub(crate) fn expand_border_style(sides: Sides<BorderStyle>, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::BorderTopStyle(sides.top));
    push(PropertyValue::BorderRightStyle(sides.right));
    push(PropertyValue::BorderBottomStyle(sides.bottom));
    push(PropertyValue::BorderLeftStyle(sides.left));
}

/// Cold helper expanding `border-width` into four longhands (`border-*-width`);
/// follows the margin/padding/border shorthand pattern.
#[inline(never)]
pub(crate) fn expand_border_width(sides: Sides<Length>, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::BorderTopWidth(sides.top));
    push(PropertyValue::BorderRightWidth(sides.right));
    push(PropertyValue::BorderBottomWidth(sides.bottom));
    push(PropertyValue::BorderLeftWidth(sides.left));
}

/// Cold helper expanding `border-color` into four longhands (`border-*-color`);
/// follows the margin/padding/border shorthand pattern.
#[inline(never)]
pub(crate) fn expand_border_color(sides: Sides<BorderColor>, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::BorderTopColor(sides.top));
    push(PropertyValue::BorderRightColor(sides.right));
    push(PropertyValue::BorderBottomColor(sides.bottom));
    push(PropertyValue::BorderLeftColor(sides.left));
}

/// `overflow` shorthand (CSS Overflow 3 §3.1
/// <https://www.w3.org/TR/css-overflow-3/#overflow-properties>) into
/// two longhands, `overflow-x` / `overflow-y`.
/// Follows the margin / padding / border shorthand
/// pattern: two axes require only two pushes.
#[inline(never)]
pub(crate) fn expand_overflow(pair: OverflowXY, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::OverflowX(pair.x));
    push(PropertyValue::OverflowY(pair.y));
}

/// Cold helper expanding the `flex` shorthand into three longhands:
/// `flex-grow` / `flex-shrink` / `flex-basis`. Follows the margin / padding / border
/// pattern. The shorthand parser (`property.rs`'s
/// `parse_flex_shorthand`, a private function that cannot be linked directly)
/// already fills in shorthand-local defaults (grow=1 / shrink=1 / basis=0px);
/// see the "Omitted-component defaults" section of the [`FlexShorthand`] docs.
/// This function only distributes the three fields into three declarations.
#[inline(never)]
pub(crate) fn expand_flex(f: FlexShorthand, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::FlexGrow(f.grow));
    push(PropertyValue::FlexShrink(f.shrink));
    push(PropertyValue::FlexBasis(f.basis));
}

/// Cold helper expanding `flex-flow` into two longhands, `flex-direction` /
/// `flex-wrap`. As in `expand_flex`, the shorthand parser
/// (`parse_flex_flow`) already fills in omitted initial components (row / nowrap).
/// This function only distributes the two fields into two declarations.
#[inline(never)]
pub(crate) fn expand_flex_flow(f: FlexFlow, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::FlexDirection(f.direction));
    push(PropertyValue::FlexWrap(f.wrap));
}

/// Cold helper expanding `gap` into two longhands, `row-gap` / `column-gap`.
/// The [`GapShorthand`] docs' second-value-omitted copy rule is already
/// applied by the parser (`parse_gap_shorthand`). This function only distributes
/// the two fields into two declarations.
#[inline(never)]
pub(crate) fn expand_gap(g: GapShorthand, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::RowGap(g.row));
    push(PropertyValue::ColumnGap(g.column));
}

/// Cold helper expanding `place-content` into two longhands, `align-content` /
/// `justify-content`. Has the same shape as [`expand_gap`]
/// (see the [`PlaceContentShorthand`] docs).
#[inline(never)]
pub(crate) fn expand_place_content(p: PlaceContentShorthand, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::AlignContent(p.align));
    push(PropertyValue::JustifyContent(p.justify));
}

/// Expands a parsed `grid-area` into its four placement longhands.
/// The parser has already filled the omitted fields of [`GridAreaShorthand`].
#[inline(never)]
pub(crate) fn expand_grid_area(area: &GridAreaShorthand, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::GridRowStart(area.row_start.clone()));
    push(PropertyValue::GridColumnStart(area.column_start.clone()));
    push(PropertyValue::GridRowEnd(area.row_end.clone()));
    push(PropertyValue::GridColumnEnd(area.column_end.clone()));
}

/// Cold helper expanding `grid-row` into two longhands, `grid-row-start` /
/// `grid-row-end`. The parser (`parse_grid_line_shorthand` in `property.rs`,
/// a private function that cannot be linked directly) already applies the
/// second-value-omitted copy rule in the [`GridLineShorthand`] docs.
///
/// `shorthand: &GridLineShorthand`: see the `PropertyValue::GridRow(ref shorthand)`
/// arm in the [`expand_shorthand_into`] docs. Unlike other shorthand expansion
/// helpers (such as `expand_flex`), this takes a reference and calls `.clone()`
/// because `GridLineValue` contains `SmolStr` and is not `Copy`.
#[inline(never)]
pub(crate) fn expand_grid_row(shorthand: &GridLineShorthand, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::GridRowStart(shorthand.start.clone()));
    push(PropertyValue::GridRowEnd(shorthand.end.clone()));
}

/// Cold helper expanding `grid-column` into two longhands, `grid-column-start` /
/// `grid-column-end`. Has the same shape as [`expand_grid_row`].
#[inline(never)]
pub(crate) fn expand_grid_column(
    shorthand: &GridLineShorthand,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::GridColumnStart(shorthand.start.clone()));
    push(PropertyValue::GridColumnEnd(shorthand.end.clone()));
}

/// Cold helper expanding `grid-template` into `grid-template-rows` /
/// `grid-template-columns` / `grid-template-areas` (see the
/// [`GridShorthand`] docs). Takes the value by reference for the same reason
/// as [`expand_grid_row`]; the clones only bump `Arc` counts.
#[inline(never)]
pub(crate) fn expand_grid_template(t: &GridShorthand, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::GridTemplateRows(t.rows.clone()));
    push(PropertyValue::GridTemplateColumns(t.columns.clone()));
    push(PropertyValue::GridTemplateAreas(t.areas.clone()));
}

/// Cold helper expanding `grid` into the explicit grid longhands (see
/// [`expand_grid_template`]) and the implicit ones, which its supported
/// `<'grid-template'>` alternative resets to their initial values (CSS Grid
/// Layout Module Level 1 §7.8). It sets neither the gutters nor the
/// placement properties.
#[inline(never)]
pub(crate) fn expand_grid(g: &GridShorthand, mut push: impl FnMut(PropertyValue)) {
    expand_grid_template(g, &mut push);
    push(PropertyValue::GridAutoRows(initial_grid_auto_track_list()));
    push(PropertyValue::GridAutoColumns(
        initial_grid_auto_track_list(),
    ));
    push(PropertyValue::GridAutoFlow(GridAutoFlowValue::Row));
}

/// Cold helper expanding `place-items` into two longhands, `align-items` /
/// `justify-items`. Has the same shape as [`expand_gap`]
/// (see the [`PlaceItemsShorthand`] docs).
#[inline(never)]
pub(crate) fn expand_place_items(p: PlaceItemsShorthand, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::AlignItems(p.align));
    push(PropertyValue::JustifyItems(p.justify));
}

/// Cold helper expanding `place-self` into two longhands, `align-self` /
/// `justify-self`. Has the same shape as [`expand_place_items`]
/// (see the [`PlaceSelfShorthand`] docs).
#[inline(never)]
pub(crate) fn expand_place_self(p: PlaceSelfShorthand, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::AlignSelf(p.align));
    push(PropertyValue::JustifySelf(p.justify));
}

/// Cold helper expanding `background-position` into its two axis longhands,
/// each holding one offset per layer (CSS Backgrounds 4 §2.6).
#[inline(never)]
pub(crate) fn expand_background_position(
    positions: &[CssPosition],
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::BackgroundPositionX(
        positions
            .iter()
            .map(|position| position.horizontal)
            .collect(),
    ));
    push(PropertyValue::BackgroundPositionY(
        positions.iter().map(|position| position.vertical).collect(),
    ));
}

/// `text-decoration` shorthand (CSS Text Decoration 4 ED §2.6
/// <https://drafts.csswg.org/css-text-decor-4/#text-decoration-property>) into
/// four longhands: `text-decoration-line` / `-thickness` / `-style` / `-color`.
/// Follows the margin / padding / border / overflow shorthand
/// pattern: the four longhands are disjoint fields in a 1:1 mapping
/// (see the "cross-axis coupling is absent" section of the `TextDecorationShorthand` docs),
/// so only four pushes are needed.
///
/// The shorthand parser (`parse_text_decoration_shorthand` in `property.rs`,
/// a private function that cannot be linked directly) already fills omitted
/// components with spec initial values (see "Initial value fill" in the
/// [`TextDecorationShorthand`] docs). This function only distributes the four
/// fields into four declarations, just as the margin/padding/border sides
/// already contain values filled with their initial values.
#[inline(never)]
pub(crate) fn expand_text_decoration(
    shorthand: TextDecorationShorthand,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::TextDecorationLine(shorthand.line));
    push(PropertyValue::TextDecorationThickness(shorthand.thickness));
    push(PropertyValue::TextDecorationStyle(shorthand.style));
    push(PropertyValue::TextDecorationColor(shorthand.color));
}

/// Expand `text-emphasis` into its style and color longhands.
#[inline(never)]
pub(crate) fn expand_text_emphasis(
    shorthand: &TextEmphasisShorthand,
    mut push: impl FnMut(PropertyValue),
) {
    push(PropertyValue::TextEmphasisStyle(shorthand.style.clone()));
    push(PropertyValue::TextEmphasisColor(shorthand.color));
}

/// Expand the `outline` shorthand into width/style/color longhands.
#[inline(never)]
pub(crate) fn expand_outline(outline: Outline, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::OutlineWidth(outline.width));
    push(PropertyValue::OutlineStyle(outline.style));
    push(PropertyValue::OutlineColor(outline.color));
}

/// Cold helper expanding the `font` shorthand into 16 longhands (six grammar
/// values plus ten reset-only subproperties; see the [`FontShorthand`] docs).
/// The shorthand parser fills omitted grammar components with spec initial
/// values, so this function distributes the six fields and assigns initial
/// values to reset-only subproperties under CSS Fonts 4 §2.1. `font-variant-caps`
/// is already distributed as a grammar longhand. Cloning `family` only bumps
/// the `Arc` (as when cloning `image` in [`BackgroundShorthand`]). Both forms of
/// `size` map directly to the corresponding [`PropertyValue`] variants (both use
/// [`PropertyKey::FontSize`]).
#[inline(never)]
pub(crate) fn expand_font(shorthand: &FontShorthand, mut push: impl FnMut(PropertyValue)) {
    push(PropertyValue::FontStyle(shorthand.style));
    push(PropertyValue::FontVariantCaps(shorthand.variant));
    push(PropertyValue::FontWeight(shorthand.weight));
    push(match shorthand.size {
        FontShorthandSize::Absolute(length) => PropertyValue::FontSize(length),
        FontShorthandSize::Relative(relative) => PropertyValue::FontSizeRelative(relative),
        FontShorthandSize::Keyword(keyword) => PropertyValue::FontSizeKeyword(keyword),
        FontShorthandSize::Calc(calc) => PropertyValue::FontSizeCalc(calc),
    });
    push(PropertyValue::LineHeight(shorthand.line_height));
    push(PropertyValue::FontFamily(shorthand.family.clone()));
    push(PropertyValue::FontKerning(FontKerning::Auto));
    push(PropertyValue::FontLanguageOverride(
        FontLanguageOverride::Normal,
    ));
    push(PropertyValue::FontOpticalSizing(FontOpticalSizing::Auto));
    push(PropertyValue::FontVariantEastAsian(
        FontVariantEastAsian::initial(),
    ));
    push(PropertyValue::FontVariantEmoji(FontVariantEmoji::Normal));
    push(PropertyValue::FontVariantLigatures(
        FontVariantLigatures::Normal,
    ));
    push(PropertyValue::FontVariantNumeric(
        FontVariantNumeric::initial(),
    ));
    push(PropertyValue::FontVariantPosition(
        FontVariantPosition::Normal,
    ));
    push(PropertyValue::FontVariationSettings(
        FontVariationSettings::Normal,
    ));
    push(PropertyValue::FontFeatureSettings(
        FontFeatureSettings::Normal,
    ));
}

/// Cold helper expanding `mask` into the mask layer longhands (CSS Masking 1
/// §7.10), one item per layer each.
#[inline(never)]
pub(crate) fn expand_mask(shorthand: &MaskShorthand, mut push: impl FnMut(PropertyValue)) {
    for key in MaskShorthand::LONGHANDS {
        if let Some(value) = shorthand.longhand(key) {
            push(value);
        }
    }
}

/// Cold helper expanding `background` into nine longhands (color/image/repeat/
/// attachment/position-x/position-y/size/clip/origin; see the
/// [`BackgroundShorthand`] docs).
/// Each per-layer longhand receives one item per layer, and the color comes
/// from the final layer.
#[inline(never)]
pub(crate) fn expand_background(
    shorthand: &BackgroundShorthand,
    mut push: impl FnMut(PropertyValue),
) {
    for key in [
        PropertyKey::BackgroundColor,
        PropertyKey::BackgroundImage,
        PropertyKey::BackgroundRepeat,
        PropertyKey::BackgroundAttachment,
        PropertyKey::BackgroundPositionX,
        PropertyKey::BackgroundPositionY,
        PropertyKey::BackgroundSize,
        PropertyKey::BackgroundClip,
        PropertyKey::BackgroundOrigin,
    ] {
        if let Some(value) = shorthand.longhand(key) {
            push(value);
        }
    }
}

/// Validate a consumer-owned value with the grammar shared by declarations and feature queries.
pub(crate) fn parse_registered_consumer_value(
    name: &str,
    input: &mut Parser<'_, '_>,
    registrations: &[ConsumerPropertyRegistration],
) -> Option<PropertyValue> {
    let registration = registrations
        .iter()
        .find(|registration| registration.matches_css_name(name))?;
    let start = input.state();
    let raw = consume_deferred_value(input)?;
    let has_deferred_substitution = contains_var_function(raw.as_str());
    if !has_deferred_substitution {
        let valid = match registration.grammar() {
            ConsumerPropertyGrammar::Integer => {
                let mut parser_input = cssparser::ParserInput::new(raw.as_str());
                let mut parser = Parser::new(&mut parser_input);
                parser
                    .parse_entirely(|parser| {
                        let value = parser
                            .expect_integer()
                            .map_err(|_| parser.new_custom_error(()))?;
                        Ok::<_, cssparser::ParseError<'_, ()>>(value)
                    })
                    .is_ok()
            }
            ConsumerPropertyGrammar::IntegerOrNone => {
                let mut parser_input = cssparser::ParserInput::new(raw.as_str());
                let mut parser = Parser::new(&mut parser_input);
                parser
                    .parse_entirely(|parser| -> Result<(), cssparser::ParseError<'_, ()>> {
                        if parser
                            .try_parse(|parser| parser.expect_ident_matching("none"))
                            .is_ok()
                        {
                            Ok(())
                        } else {
                            parser
                                .expect_integer()
                                .map(|_| ())
                                .map_err(|_| parser.new_custom_error(()))
                        }
                    })
                    .is_ok()
            }
            ConsumerPropertyGrammar::Text => parse_consumer_text_value(raw.as_str()).is_some(),
            ConsumerPropertyGrammar::Keyword(keywords) => {
                parse_consumer_keyword(raw.as_str(), keywords).is_some()
            }
        };
        if !valid {
            input.reset(&start);
            return None;
        }
    }
    Some(PropertyValue::CustomProperty(CustomProperty {
        name: registration.storage_name(),
        value: raw,
    }))
}

/// Whether `raw` calls `var()` anywhere, judged from real `Function` tokens so
/// that a quoted `"var("` or an escaped spelling is classified like the
/// tokenizer sees it. Nesting deeper than the scanner's limit counts as a
/// call, which defers validation to substitution time rather than rejecting.
fn contains_var_function(raw: &str) -> bool {
    fn scan(parser: &mut Parser<'_, '_>, depth: usize) -> bool {
        if depth > crate::MAX_CSS_NESTING_DEPTH {
            return true;
        }
        loop {
            let token = match parser.next_including_whitespace_and_comments() {
                Ok(token) => token.clone(),
                Err(_) => return false,
            };
            let nested = match token {
                cssparser::Token::Function(name) if name.eq_ignore_ascii_case("var") => {
                    return true;
                }
                cssparser::Token::Function(_)
                | cssparser::Token::ParenthesisBlock
                | cssparser::Token::SquareBracketBlock
                | cssparser::Token::CurlyBracketBlock => true,
                _ => false,
            };
            if nested
                && parser
                    .parse_nested_block(|nested| {
                        Ok::<_, cssparser::ParseError<'_, ()>>(scan(nested, depth + 1))
                    })
                    .unwrap_or(false)
            {
                return true;
            }
        }
    }
    let mut parser_input = cssparser::ParserInput::new(raw);
    let mut parser = Parser::new(&mut parser_input);
    scan(&mut parser, 0)
}

/// The registered spelling of a keyword-grammar value that is exactly one
/// listed identifier.
pub(crate) fn parse_consumer_keyword(
    raw: &str,
    keywords: &'static [&'static str],
) -> Option<&'static str> {
    let mut parser_input = cssparser::ParserInput::new(raw);
    let mut parser = Parser::new(&mut parser_input);
    parser
        .parse_entirely(
            |parser| -> Result<&'static str, cssparser::ParseError<'_, ()>> {
                let ident = parser.expect_ident().cloned()?;
                keywords
                    .iter()
                    .copied()
                    .find(|keyword| keyword.eq_ignore_ascii_case(&ident))
                    .ok_or_else(|| parser.new_custom_error(()))
            },
        )
        .ok()
}

/// Parse one declaration, including importance and exhaustive consumption.
pub(crate) fn parse_declaration_value<'i>(
    name: CowRcStr<'i>,
    input: &mut Parser<'i, '_>,
    consumer_properties: &[ConsumerPropertyRegistration],
) -> Result<ParsedDeclaration, ParseError<'i, ()>> {
    parse_declaration_value_in_context(name, input, consumer_properties, DeclarationContext::Css)
}

fn parse_declaration_value_in_context<'i>(
    name: CowRcStr<'i>,
    input: &mut Parser<'i, '_>,
    consumer_properties: &[ConsumerPropertyRegistration],
    context: DeclarationContext,
) -> Result<ParsedDeclaration, ParseError<'i, ()>> {
    let value = parse_registered_consumer_value(name.as_ref(), input, consumer_properties)
        .or_else(|| crate::property::parse_value_in_context(name.as_ref(), input, context))
        .ok_or_else(|| input.new_custom_error(()))?;
    let important = input.try_parse(cssparser::parse_important).is_ok();
    // Exhaustive consumption: trailing garbage after the value (and optional
    // `!important`) must reject the whole declaration rather than silently
    // accepting a prefix (e.g. `color: red garbage` / `font-size: 16px 20px`).
    input
        .expect_exhausted()
        .map_err(|e: cssparser::BasicParseError<'i>| -> ParseError<'i, ()> { e.into() })?;
    Ok(ParsedDeclaration {
        value,
        important,
        logical: crate::logical::longhand_side(name.as_ref()),
    })
}

/// Per-declaration parser for cssparser::RuleBodyParser.
struct DeclParser<'a> {
    consumer_properties: &'a [ConsumerPropertyRegistration],
    context: DeclarationContext,
    /// Whether declarations other than custom properties that use a
    /// viewport-percentage length are dropped; see
    /// [`parse_page_context_declaration_block`].
    drop_viewport_lengths: bool,
}

impl<'i, 'a> DeclarationParser<'i> for DeclParser<'a> {
    type Declaration = ParsedDeclaration;
    type Error = ();

    fn parse_value<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
        _declaration_start: &ParserState,
    ) -> Result<ParsedDeclaration, ParseError<'i, Self::Error>> {
        if self.drop_viewport_lengths
            && !name.starts_with("--")
            && crate::property::has_viewport_length(input)
        {
            return Err(input.new_custom_error(()));
        }
        parse_declaration_value_in_context(name, input, self.consumer_properties, self.context)
    }
}

// The at-rule parser does nothing (drops any @rule inside a block).
impl<'i, 'a> AtRuleParser<'i> for DeclParser<'a> {
    type Prelude = ();
    type AtRule = ParsedDeclaration;
    type Error = ();
}

// The qualified-rule parser (nested rules) also does nothing: nested rules in a block are dropped.
impl<'i, 'a> QualifiedRuleParser<'i> for DeclParser<'a> {
    type Prelude = ();
    type QualifiedRule = ParsedDeclaration;
    type Error = ();
}

impl<'i, 'a> RuleBodyItemParser<'i, ParsedDeclaration, ()> for DeclParser<'a> {
    fn parse_qualified(&self) -> bool {
        false
    }
    fn parse_declarations(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests;
