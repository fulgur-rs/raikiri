//! Computed-value types and conversion from specified to computed values (absolutization).
//!
//! This module **separates the value layers**. Its absolutization functions take
//! [`Length`] / [`LengthOrAuto`] / [`LineHeight`] / [`Border`] from
//! [`crate::property`] as **input** and produce the `Computed*` types as **output**.
//! Thus the `Computed*` types identify themselves as computed-layer values.
//! [`crate::computed::ComputedValues`] remains the per-node aggregate struct in
//! `computed.rs`; this module contains only value types and conversion functions.
//!
//! **The reverse does not hold: [`Length`] and similar types do not identify
//! themselves as specified-layer values.** They are specified-layer values when
//! passed to this module, but a value's **origin determines its layer**, not its
//! type. The page path (`cascade_page`) carries a bag of
//! `PropertyValue`s, so it carries **computed values in [`Length`] too**.
//! The canonical explanation is in the [`Length`] documentation (the section
//! explaining that its layer depends on origin, not its type). The documentation
//! of [`crate::page::PageCascadeResult::declarations`] defines what the page path
//! guarantees. This section only summarizes the layer relationship; individual
//! API contracts appear in their own documentation.
//!
//! # Why absolutization is a separate phase
//!
//! CSS Cascade 5 §7.2 "Inheritance"
//! (<https://www.w3.org/TR/css-cascade-5/#inheriting>) states:
//! "The inherited value of a property on an element is the computed value of the
//! property on the element's parent element." Inheritance therefore carries
//! **computed values**: `em` and `rem` must already be absolutized by then.
//!
//! Absolutization must also be **separate from applying cascade winners**.
//! The `font-size` that defines the basis for `padding: 2em` is known only after
//! all winners for that node have been applied. We cannot absolutize while
//! applying winners one by one (property application order is not guaranteed).
//!
//! The signatures of this module's functions provide the inputs needed to honor
//! that constraint: they are pure functions that do not touch the set of cascade
//! winners and **take the font-size basis as an argument**. A signature only
//! guarantees these two facts, however: the function itself does not apply
//! winners, and the caller explicitly supplies the basis.
//!
//! **The types do not enforce ordering.** The argument is just a
//! [`ComputedLength`]. An incorrect implementation could call a function here
//! after each winner, passing the parent's font-size or an intermediate value
//! from before phase 2. This would still type-check. Thus this module enforces
//! the constraint **by convention**, illustrated by the doctest below.
//!
//! **The cascade pipeline does not rely on that convention**: it limits entry
//! into absolutization to `SpecifiedValues::finalize` and
//! `SpecifiedValues::finalize_as_root`, and encapsulates phase 3 in a private
//! function that does not accept `parent_font_size`. We chose not to add
//! `OwnFontSize` / `ParentFontSize` newtypes: each entry point has only two lines
//! where the constraint matters, whereas newtypes would change the signatures
//! of this module's public functions and all their doctests.
//!
//! # Expected call order: four stages (phases 1 / 2 / 2.5 / 3)
//!
//! Phase 2.5 (absolutizing line-height) was added later. A box property such as
//! `padding: 2lh` needs this node's line-height to be resolved **first** to use
//! `1lh` (for the same reason that font-size is resolved first in phase 2).
//!
//! `parent_line_height_basis` (the **parent element's** resolved used line-height)
//! is also needed in phase 2 for `font-size`'s self-referential `lh` (see the
//! `resolve_font_size` documentation). **This does not reverse the phase 2 →
//! 2.5 order**: the basis is not the result of phase 2.5 for **this** node; it is
//! the result of phase 2.5 for the **parent** node, already resolved in a separate
//! recursive call. The tree walk processes parents before children, so the value
//! is available **before** phase 2 of this node. The caller simply computes
//! `parent_line_height_basis` before calling phase 2 for this node (as below and
//! in `SpecifiedValues::finalize`).
//!
//! ```
//! use raikiri_style::{
//!     ComputedLength, ComputedLengthPercentage, ComputedLineHeight, ResolveContext,
//!     resolve_font_size, resolve_length_percentage, resolve_line_height,
//!     used_line_height_length,
//! };
//! use raikiri_style::property::{Length, LineHeight};
//!
//! // The parent's computed font-size and line-height were carried by inheritance.
//! // The parent node has already been processed, so both are known before this
//! // node is processed.
//! let parent_font_size = ComputedLength(16.0);
//! let parent_line_height = ComputedLineHeight::Normal;
//! let ctx = ResolveContext::new(ComputedLength(16.0));
//!
//! // Compute the parent's line-height basis (used for self-referential `lh` in
//! // both `font-size` and `line-height`) before this node's phase 2.
//! let parent_line_height_basis = used_line_height_length(parent_line_height, parent_font_size);
//!
//! // Phase 1: stage cascade winners in specified form (in any order).
//! let specified_font_size = Length::Em(1.5);
//! let specified_line_height = LineHeight::Number(1.5);
//! let specified_padding_top = Length::Lh(2.0);
//!
//! // Phase 2: absolutize font-size against the **parent** basis.
//! let font_size = resolve_font_size(
//!     specified_font_size,
//!     parent_font_size,
//!     parent_line_height_basis,
//!     &ctx,
//! );
//! assert_eq!(font_size, ComputedLength(24.0));
//!
//! // Phase 2.5: absolutize line-height. `<number>` uses this node's newly
//! // resolved font-size; self-referential `lh`/`rlh` uses the parent's line-height
//! // (see the `resolve_line_height` documentation). This example uses `<number>`.
//! let line_height =
//!     resolve_line_height(specified_line_height, font_size, parent_line_height_basis, &ctx);
//! assert_eq!(line_height, ComputedLineHeight::Number(1.5));
//!
//! // Phase 3: absolutize the rest against this node's **resolved** font-size and line-height.
//! // `padding: 2lh` uses the own line-height from phase 2.5 (1.5 * 24px = 36px).
//! let own_line_height = used_line_height_length(line_height, font_size);
//! let padding_top =
//!     resolve_length_percentage(specified_padding_top, font_size, own_line_height, &ctx);
//! assert_eq!(padding_top, ComputedLengthPercentage::Px(72.0)); // 2 * 36
//! ```
//!
//! # Why these computed types do or do not use `#[non_exhaustive]`
//!
//! **This is not a crate-wide rule.** Public enums in `property.rs`, including
//! specified-layer [`Length`] / [`LengthOrAuto`] / [`LineHeight`] / [`Border`],
//! use `#[non_exhaustive]` even for sum types (a convention shared by similar
//! enums in this crate). Only the computed types in this module depart from
//! that convention, due to the **explicit trade-off** below, not merely because
//! they are sum types.
//!
//! - [`ComputedLengthPercentage`] / [`ComputedLengthPercentageOrAuto`] /
//!   [`ComputedLineHeight`] / [`ComputedTabSize`] — **not marked** (the trade-off
//!   below requires downstream consumers to match exhaustively).
//! - [`ComputedBorder`] / `ResolveContext` — **marked**. Adding a field does
//!   not make downstream matches fail quietly; source compatibility is a gain.
//! - [`ComputedLength`] — **not marked**, to let downstream code construct
//!   `ComputedLength(16.0)` positionally (`#[non_exhaustive]` would prohibit it).
//!
//! This decision does **not** mean the spec fixes the number of variants.
//! CSS Values 4 §5.6.1 "Computation and Combination of Percentage and Dimension
//! Mixes" (<https://www.w3.org/TR/css-values-4/#combine-mixed>) states verbatim:
//!
//! > The computed value of a percentage-dimension mix is defined as
//! > - a computed dimension if the percentage component is zero or is defined
//! >   specifically to compute to a dimension value
//! > - a computed percentage if the dimension component is zero
//! > - a computed calc() expression otherwise
//!
//! The spec thus defines three forms of computed `<length-percentage>`: px,
//! percentage, and **calc()**. Adding css-variables-and-math support will
//! necessarily add a `Calc` variant. We accept the following **explicit trade-off**:
//!
//! - **Benefit**: downstream code can use exhaustive matches now. We can remove
//!   the defensive `_ => length(0.0)` in `raikiri-dom`'s `layout.rs`, letting
//!   type checking catch a class of failures that would otherwise be silent.
//! - **Cost**: adding `Calc` later requires one coordinated breaking change
//!   across raikiri-style / raikiri-dom / raikiri.
//! - **Reason**: downstream code must handle `calc()`. A compile error is safer
//!   than `#[non_exhaustive]` allowing it to silently fall back to 0px.
//!
//! CSS Values 4 §10.11 "Computed Value"
//! (<https://www.w3.org/TR/css-values-4/#calc-computed-value>) also states:
//! "Where percentages are not resolved at computed-value time, they
//! are not resolved in math functions, e.g. `calc(100% - 100% + 1px)` resolves to
//! `calc(0% + 1px)`, not to `1px`." For properties that retain percentages in
//! the computed layer, the calc() form therefore **survives** as a computed value.
//!
//! Note that `#[non_exhaustive]` provides **source compatibility** (downstream
//! matches need no new arm), not immunity from recompilation: changing a
//! dependency naturally recompiles downstream code.
//!
//! [`ComputedLength`] is outside this trade-off; see that type's documentation.

use std::sync::{Arc, OnceLock};

use smol_str::SmolStr;

use crate::computed::INITIAL_FONT_SIZE_PX;
use crate::property::{
    Angle, AngularColorStop, BackgroundImage, BackgroundSize, Border, BorderColor, BorderRadius,
    BorderSpacingValue, BorderStyle, BoxShadowItem, CalcLengthPercentage, ComparedPercentage,
    ConicGradient, ContainIntrinsicLength, ContainIntrinsicSize, CssPosition, CssPositionOffset,
    FlexBasisValue, Gradient, GradientColorInterpolation, GradientColorStop, GridInflexibleBreadth,
    GridRepeatCount, GridTemplateTracks, GridTrackBreadth, GridTrackList, GridTrackListComponent,
    GridTrackRepeat, GridTrackSize, Length, LengthOrAuto, LengthOrNormal, LengthPercentageCalc,
    LengthPercentageOrCalc, LetterSpacingValue, LineHeight, LinearGradient, MixColorSpace,
    OffsetAnchor, OffsetPosition, Outline, OutlineColor, OutlineStyle, RadialGradient, RadialSize,
    RelativeCalcLengthPercentage, RelativeCalcUnit, TabSize, TextDecorationInset,
    TextDecorationThickness, TextIndentLength, TextShadowColor, TextShadowItem, TextShadowLength,
    TextUnderlineOffset, TransformFunction, VerticalAlign, WordSpacingValue,
};

// ---------------------------------------------------------------------------
// Computed-layer value types
// ---------------------------------------------------------------------------

/// Computed `<length>` — an **absolute length in px**.
///
/// Used for computed values of properties such as `font-size` and
/// `border-*-width`, whose grammar does not accept `<percentage>`.
///
/// # Primary sources (§ title + anchor)
///
/// - CSS Values 4 §6 "Distance Units: the `<length>` type"
///   (<https://www.w3.org/TR/css-values-4/#lengths>): "The computed value of a
///   length (computed length) is the specified length resolved to an absolute
///   length, and its unit is not distinguished: it can be represented by any
///   absolute length unit (but will be serialized using its canonical unit,
///   px)." This type chooses a representation in px.
/// - CSS Fonts 4 §2.5 "Font size: the font-size property"
///   (<https://www.w3.org/TR/css-fonts-4/#propdef-font-size>):
///   "Computed value: an absolute length".
///
/// # Why `#[non_exhaustive]` is absent (outside the module doc's trade-off)
///
/// This type is a newtype with one f32 payload; adding `calc()` does not change
/// its representation. `font-size: calc(1em + 2px)` resolves completely to a
/// `<length>` at computed-value time. See CSS Values 4 §6 above (computed
/// lengths resolve to absolute lengths), and CSS Values 4 §10.11 "Computed Value"
/// (<https://www.w3.org/TR/css-values-4/#calc-computed-value>): "The computed
/// value of a math function is its calculation tree simplified, using all the
/// information available at computed value time. (Such as the em to px ratio,
/// how to resolve percentages in some properties, etc.)"
///
/// **§5.6.1 `#combine-mixed` does not support this claim**: that section covers
/// *mixing percentage and dimension components*, whereas `1em + 2px` adds two
/// dimensions.
///
/// This type is also a tuple struct with one `pub f32` field. Downstream code
/// should be able to construct `ComputedLength(16.0)` positionally;
/// `#[non_exhaustive]` would prohibit that. This differs from how the module
/// documentation treats product types.
///
/// ```
/// use raikiri_style::ComputedLength;
///
/// let fs = ComputedLength(16.0);
/// assert_eq!(fs.px(), 16.0);
/// assert_eq!(ComputedLength::ZERO, ComputedLength(0.0));
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComputedLength(pub f32);

impl ComputedLength {
    /// `0px`, matching the specified initial value for padding / margin / border-width.
    pub const ZERO: Self = Self(0.0);

    /// Return the value in px.
    pub fn px(self) -> f32 {
        self.0
    }
}

/// Computed `text-decoration-inset`: `auto` or two absolute endpoint lengths.
///
/// The specified property accepts font-relative lengths, so the computed layer
/// must not retain [`crate::property::Length`] values that still need a font
/// basis. Paint consumes this type as an inline-axis trim/extension.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedTextDecorationInset {
    /// Let the decoration implementation use its automatic endpoint behavior.
    Auto,
    /// Start/end endpoint offsets in CSS pixels.
    Lengths {
        /// Inline-start trim (negative values extend the line).
        start: ComputedLength,
        /// Inline-end trim (negative values extend the line).
        end: ComputedLength,
    },
}

/// Computed `text-decoration-thickness`: a keyword or an absolute CSS length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedTextDecorationThickness {
    /// `auto`, the initial value.
    Auto,
    /// `from-font`, retaining font-derived decoration thickness behavior.
    FromFont,
    /// An absolute computed length in CSS pixels.
    Length(ComputedLength),
}

/// Computed `text-underline-offset`: `auto`, a fixed CSS-pixel offset, or a
/// percentage of the font size.
///
/// The property is inherited. A length becomes an absolute value at the
/// declaring element and is lifted back to `px` when a child inherits it. A
/// Percentage terms stay relative (CSS Text Decoration 4 §2.8 says the value
/// inherits as a relative value and therefore scales when the font changes).
/// Consumers resolve percentages against the decorating element's own
/// computed font size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedTextUnderlineOffset {
    /// Let the user agent choose the underline offset.
    Auto,
    /// Fixed offset from the underline's zero position in CSS pixels.
    Length(ComputedLength),
    /// Percentage of 1em of the element the value is used on.
    Percent(f32),
    /// Mixed percentage and absolute-length `calc()` after `em` resolution.
    Calc(crate::property::CalcLengthPercentage),
}

/// Computed `<length-percentage>` — px or a percentage.
///
/// Used for properties such as `padding-*` whose grammar accepts
/// `<length-percentage>` and whose percentage basis (containing-block width) is
/// determined at the **used-value layer**. Percentages **remain** in the
/// computed layer.
///
/// # Primary sources (§ title + anchor)
///
/// - CSS Values 4 §5.5.1 "Computation and Combination of `<percentage>`"
///   (<https://www.w3.org/TR/css-values-4/#combine-percentages>): "Unless
///   otherwise specified (such as in font-size, which computes its
///   `<percentage>` values to `<length>`), the computed value of a percentage is
///   the specified percentage."
/// - CSS Box 3 `padding-top` propdef
///   (<https://www.w3.org/TR/css-box-3/#propdef-padding-top>):
///   "Value: `<length-percentage [0,∞]>`" / "Computed value: a computed
///   `<length-percentage>` value".
/// - CSS Cascade 5 §4.5 "Used Values"
///   (<https://www.w3.org/TR/css-cascade-5/#used>): resolving against the
///   containing-block width belongs to the used-value layer (taffy's job here).
///
/// [`Percent`](Self::Percent) retains the **authored number unchanged**
/// (`50%` → `Percent(50.0)`, with no `/ 100.0`), matching the convention of
/// specified-layer [`Length::Percent`].
///
/// For the choice not to use `#[non_exhaustive]` and its trade-off, see the
/// [module doc](crate::resolve).
///
/// ```
/// use raikiri_style::{
///     ComputedLength, ComputedLengthPercentage, ResolveContext, resolve_length_percentage,
/// };
/// use raikiri_style::property::Length;
///
/// let ctx = ResolveContext::initial();
/// let font_size = ComputedLength(20.0);
///
/// // Pass the percentage through without absolutizing it (its basis is set at used-value time).
/// let p = resolve_length_percentage(Length::Percent(50.0), font_size, None, &ctx);
/// assert_eq!(p, ComputedLengthPercentage::Percent(50.0));
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedLengthPercentage {
    /// Absolutized length in px.
    Px(f32),
    /// Percentage — retain the authored number (`50%` → `Percent(50.0)`).
    Percent(f32),
}

/// Computed value of a `<length-percentage>` that may be a mixed `calc()`
/// (`padding-*` and the length sides of `border-image-width`): the specified
/// [`LengthPercentageOrCalc`] with its font-relative and viewport terms
/// absolutized. The percentage of a calc is resolved against its basis at
/// used-value time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedLengthPercentageOrCalc {
    /// Absolutized length in px.
    Px(f32),
    /// Percentage — retain the authored number (`50%` → `Percent(50.0)`).
    Percent(f32),
    /// A percentage with an absolute-length offset.
    Calc(CalcLengthPercentage),
}

impl ComputedLengthPercentageOrCalc {
    /// The used value in px against the percentage `basis`.
    ///
    /// The properties that carry this type (`padding-*` and the length sides
    /// of `border-image-width`) do not accept negative values, so a `calc()`
    /// sum that resolves below zero clamps to zero (CSS Values 4 "Range
    /// Checking", <https://www.w3.org/TR/css-values-4/#calc-range>).
    pub fn resolve(self, basis: f32) -> f32 {
        match self {
            Self::Px(px) => px,
            Self::Percent(percent) => basis * percent / 100.0,
            Self::Calc(calc) => (calc.px + basis * calc.percent / 100.0).max(0.0),
        }
    }

    /// The used value in px against the percentage `basis`, without the
    /// clamp of [`Self::resolve`], for a value that may be negative such as
    /// a `translate()` argument. It is computed in double precision, as the
    /// painter composes transforms.
    pub fn resolve_signed(self, basis: f64) -> f64 {
        match self {
            Self::Px(px) => f64::from(px),
            Self::Percent(percent) => basis * f64::from(percent) / 100.0,
            Self::Calc(calc) => f64::from(calc.px) + basis * f64::from(calc.percent) / 100.0,
        }
    }

    /// Whether the value depends on its percentage basis.
    pub fn has_percent(self) -> bool {
        match self {
            Self::Px(_) => false,
            Self::Percent(_) => true,
            Self::Calc(calc) => calc.percent != 0.0,
        }
    }
}

/// Computed value of a `padding-*` side: a [`ComputedLengthPercentageOrCalc`],
/// or a comparison function (`min()`, `max()`, `clamp()`) whose percentage
/// leaves resolve together against the used basis.
#[derive(Clone, Debug, PartialEq)]
pub enum ComputedPadding {
    /// A length, percentage or linear `calc()`.
    Linear(ComputedLengthPercentageOrCalc),
    /// A comparison function with absolutized length leaves.
    Math(std::sync::Arc<crate::property::ComputedLengthMath>),
}

impl ComputedPadding {
    /// The used value in px against the percentage `basis`, clamped to zero
    /// because `padding-*` does not accept negative values (CSS Values 4
    /// "Range Checking", <https://www.w3.org/TR/css-values-4/#calc-range>).
    /// A comparison whose branches overflow resolves to zero.
    pub fn resolve(&self, basis: f32) -> f32 {
        match self {
            Self::Linear(value) => value.resolve(basis),
            Self::Math(math) => {
                let value = math.resolve(basis);
                if value.is_finite() {
                    value.max(0.0)
                } else {
                    0.0
                }
            }
        }
    }
}

impl From<ComputedLengthPercentage> for ComputedPadding {
    fn from(value: ComputedLengthPercentage) -> Self {
        Self::Linear(value.into())
    }
}

impl From<ComputedLengthPercentageOrCalc> for ComputedPadding {
    fn from(value: ComputedLengthPercentageOrCalc) -> Self {
        Self::Linear(value)
    }
}

impl From<ComputedLengthPercentage> for ComputedLengthPercentageOrCalc {
    fn from(value: ComputedLengthPercentage) -> Self {
        match value {
            ComputedLengthPercentage::Px(px) => Self::Px(px),
            ComputedLengthPercentage::Percent(percent) => Self::Percent(percent),
        }
    }
}

/// Computed `text-indent` value. Unlike other length-percentage properties,
/// this property needs a mixed calc form to preserve percentage and px terms
/// through computed-value serialization.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedTextIndent {
    /// Absolute length in CSS px.
    Px(f32),
    /// Unresolved percentage coefficient (`20%` is `20.0`).
    Percent(f32),
    /// Mixed percentage and absolute-length `calc()`.
    Calc(crate::property::CalcLengthPercentage),
}

/// Computed `letter-spacing` value with percentages retained for later use.
///
/// [`crate::computed::ComputedValues::letter_spacing`] holds the used length,
/// with the percentage resolved against the element's font size; this value
/// preserves the CSS computed form for style serialization and inheritance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedLetterSpacing {
    /// Computed absolute length in CSS px.
    Px(f32),
    /// Unresolved percentage coefficient (`110%` is `110.0`).
    Percent(f32),
    /// Mixed computed percentage and absolute-length terms.
    Calc(CalcLengthPercentage),
}

/// CSS Text 4 `word-spacing` computed values use the same shape as
/// [`ComputedLetterSpacing`]: percentages remain deferred and mixed calcs keep
/// their percentage and absolute-length terms.
pub type ComputedWordSpacing = ComputedLetterSpacing;

/// Computed `<length-percentage> | auto`.
///
/// Used for computed values of `margin-*` / `width` / `height`.
///
/// # Primary sources (§ title + anchor)
///
/// - CSS Box 3 `margin-top` propdef
///   (<https://www.w3.org/TR/css-box-3/#propdef-margin-top>):
///   "Value: `<length-percentage> | auto`" / "Computed value: the keyword auto
///   or a computed `<length-percentage>` value".
/// - CSS Sizing 3 §3.1.1 "Preferred Size Properties: the width and height
///   properties"
///   (<https://www.w3.org/TR/css-sizing-3/#preferred-size-properties>):
///   "Value: auto | `<length-percentage>` | min-content | max-content |
///   fit-content(`<length-percentage>`)" / "Computed value: as specified, with
///   `<length-percentage>` values computed". The latter directly justifies
///   this type: lengths are absolutized and percentages pass through. The
///   sizing keywords stay keywords, and the limit of `fit-content()` is
///   absolutized the same way (see [`Self::FitContentOf`]).
///
/// The meaning of [`Auto`](Self::Auto) depends on the property (distribution
/// of available space for margins, automatic size calculation for width/height).
/// Keep the variant property-agnostic, as with specified-layer
/// [`LengthOrAuto::Auto`].
///
/// For the choice not to use `#[non_exhaustive]` and its trade-off, see the
/// [module doc](crate::resolve).
///
/// ```
/// use raikiri_style::{
///     ComputedLength, ComputedLengthPercentageOrAuto, ResolveContext,
///     resolve_length_percentage_or_auto,
/// };
/// use raikiri_style::property::LengthOrAuto;
///
/// let ctx = ResolveContext::initial();
/// let auto = resolve_length_percentage_or_auto(
///     LengthOrAuto::Auto,
///     ComputedLength(16.0),
///     None,
///     &ctx,
/// );
/// assert_eq!(auto, ComputedLengthPercentageOrAuto::Auto);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub enum ComputedLengthPercentageOrAuto {
    /// Absolutized length in px.
    Px(f32),
    /// Percentage — retain the authored number (`50%` → `Percent(50.0)`).
    Percent(f32),
    /// A mixed-unit `calc()` retained for used-value resolution.
    Calc(crate::property::CalcLengthPercentage),
    /// An absolutized comparison with percentages retained for used values.
    Math(std::sync::Arc<crate::property::ComputedLengthMath>),
    /// The `auto` keyword.
    Auto,
    /// The `min-content` sizing keyword, kept as specified.
    MinContent,
    /// The `max-content` sizing keyword, kept as specified.
    MaxContent,
    /// The bare `fit-content` sizing keyword, kept as specified.
    FitContent,
    /// The `fit-content(<length-percentage>)` function with its limit
    /// absolutized; a percentage in the limit stays unresolved until the
    /// containing block's inline size is known.
    FitContentOf(ComputedLengthPercentageOrCalc),
    /// The `stretch` sizing keyword (and its legacy spelling
    /// `-webkit-fill-available`), kept as specified. It takes its size from
    /// the containing block, not from the content, so it is no content
    /// keyword (see [`Self::is_content_keyword`]).
    Stretch,
}

impl From<ComputedLengthPercentageOrCalc> for ComputedLengthPercentageOrAuto {
    fn from(value: ComputedLengthPercentageOrCalc) -> Self {
        match value {
            ComputedLengthPercentageOrCalc::Px(px) => Self::Px(px),
            ComputedLengthPercentageOrCalc::Percent(percent) => Self::Percent(percent),
            ComputedLengthPercentageOrCalc::Calc(calc) => Self::Calc(calc),
        }
    }
}

impl ComputedLengthPercentageOrAuto {
    /// Whether this is one of the sizing keywords (`min-content`,
    /// `max-content`, `fit-content`) or the `fit-content()` function that take
    /// the size from the box's content rather than from its containing block
    /// (CSS Sizing 3 §3.1.1).
    #[must_use]
    pub const fn is_content_keyword(&self) -> bool {
        matches!(
            self,
            Self::MinContent | Self::MaxContent | Self::FitContent | Self::FitContentOf(_)
        )
    }
}

/// Computed `column-width`: an absolute length or `auto`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedColumnWidth {
    /// Automatic column width.
    Auto,
    /// Absolute used length in CSS pixels.
    Px(f32),
}

/// Offset for one axis of a computed `<position>` (the computed counterpart
/// of [`crate::property::CssPositionOffset`]). Edge information (`Start`/`End`)
/// is retained. Converting to a final pixel position (`100% - offset` for `End`)
/// requires the size of the background-positioning area and remains a used-value
/// responsibility (see [`crate::property::CssPositionOffset`]).
///
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ComputedCssPositionOffset {
    /// Offset from the start edge (`left`/`top`).
    Start(ComputedLengthPercentage),
    /// Offset from the end edge (`right`/`bottom`).
    End(ComputedLengthPercentage),
    /// A percentage with an absolute-length offset, measured from the start
    /// edge (see [`crate::property::CssPositionOffset::Calc`]).
    Calc(CalcLengthPercentage),
    /// A comparison of percentages whose winner depends on the sign of the
    /// free space, measured from the start edge (see
    /// [`crate::property::CssPositionOffset::Compared`]). The used value picks
    /// the percentage with [`ComparedPercentage::percent_for_basis`].
    Compared(ComparedPercentage),
}

/// Computed `<position>` (counterpart of [`crate::property::CssPosition`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ComputedCssPosition {
    /// Horizontal-axis offset.
    pub horizontal: ComputedCssPositionOffset,
    /// Vertical-axis offset.
    pub vertical: ComputedCssPositionOffset,
}

/// Computed `offset-position` (counterpart of
/// [`crate::property::OffsetPosition`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ComputedOffsetPosition {
    /// `normal`.
    Normal,
    /// `auto`.
    Auto,
    /// A position in the reference box.
    Position(ComputedCssPosition),
}

/// Computed `offset-anchor` (counterpart of
/// [`crate::property::OffsetAnchor`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ComputedOffsetAnchor {
    /// `auto`.
    Auto,
    /// A position in the element's reference box.
    Position(ComputedCssPosition),
}

/// Computed `background-size` (the computed counterpart of
/// [`crate::property::BackgroundSize`]).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ComputedBackgroundSize {
    /// `[ <length-percentage [0,∞]> | auto ]{1,2}` — each axis independently.
    Explicit {
        /// Horizontal-axis size.
        width: ComputedLengthPercentageOrAuto,
        /// Vertical-axis size.
        height: ComputedLengthPercentageOrAuto,
    },
    /// The `cover` keyword.
    Cover,
    /// The `contain` keyword.
    Contain,
}

/// Computed `flex-basis`.
///
/// CSS Flexible Box Layout Module Level 1 §7.2.3
/// (<https://www.w3.org/TR/css-flexbox-1/#flex-basis-property>): "Computed
/// value: specified keyword or a computed `<length-percentage>` value".
/// `auto` / `content` remain keywords in the computed layer; other values are
/// absolutized to `Px` / `Percent`, or to `Calc` for a mixed percentage and
/// length. This is the `content`-keyword counterpart of
/// [`ComputedLengthPercentageOrAuto`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedFlexBasis {
    /// Absolutized length in px.
    Px(f32),
    /// Percentage — retain the authored number.
    Percent(f32),
    /// The `auto` keyword.
    Auto,
    /// The `content` keyword (see the distinction from `auto` in the
    /// [`crate::property::FlexBasisValue`] documentation).
    Content,
    /// The `min-content` keyword remains distinct in the computed layer. The taffy bridge
    /// approximates it as `auto` (see `bridge_flex` in `crates/raikiri-dom/src/layout.rs`).
    MinContent,
    /// The `max-content` keyword — same approximation.
    MaxContent,
    /// The bare `fit-content` keyword — same approximation.
    FitContent,
    /// The `stretch` keyword (CSS Sizing 4 §5.1): the flex container's inner
    /// main size less the margins of the item.
    Stretch,
    /// A mixed percentage and length, resolved against the flex container's
    /// inner main size at used-value time.
    Calc(CalcLengthPercentage),
}

/// Computed `row-gap` / `column-gap`.
///
/// CSS Box Alignment Module Level 3 §8.1 propdef `row-gap`/`column-gap`
/// (<https://www.w3.org/TR/css-align-3/#propdef-row-gap>): "Computed value:
/// specified keyword, else a computed `<length-percentage>` value". Unlike
/// `normal` for `letter-spacing`/`word-spacing`, which resolves to
/// [`ComputedLength`] (see `resolve_length_or_normal`), gap's `normal` remains
/// a keyword in the computed layer. The spec says "specified keyword" here,
/// not "Computes to: normal"; the type preserves that distinction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedLengthPercentageOrNormal {
    /// Absolutized length in px.
    Px(f32),
    /// Percentage — retain the authored number.
    Percent(f32),
    /// The `normal` keyword — the specified initial value.
    Normal,
    /// A percentage with an absolute-length offset, resolved against the
    /// percentage basis at used-value time and clamped to zero there.
    Calc(CalcLengthPercentage),
}

/// Computed `contain-intrinsic-width` / `contain-intrinsic-height`.
///
/// CSS Box Sizing 4 §5 propdef `contain-intrinsic-width`
/// (<https://drafts.csswg.org/css-sizing-4/#intrinsic-size-override>):
/// "Computed value: the keyword `none` or an absolute length, optionally
/// preceded by the keyword `auto`".
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ComputedContainIntrinsicSize {
    /// Whether the `auto` keyword is present.
    pub auto: bool,
    /// The absolute length, or `None` for the keyword `none`.
    pub length: Option<ComputedLength>,
}

impl ComputedContainIntrinsicSize {
    /// The initial value, `none`.
    pub const NONE: Self = Self {
        auto: false,
        length: None,
    };
}

/// Computed `<track-breadth>` / `<inflexible-breadth>` (CSS Grid Layout
/// Module Level 1 §7.2.1).
///
/// Collapse [`crate::property::GridTrackBreadth`] and
/// [`crate::property::GridInflexibleBreadth`] into **one computed type**.
/// Their separation in the specified layer only enforces the parse-time
/// constraint that `minmax()` rejects `<flex>` (`fr`) on its minimum side
/// (see the "fixed-size constraint" in [`GridTrackSize`]). After parsing,
/// that constraint has already been enforced: a minimum cannot structurally
/// contain [`Self::Flex`]. The `MinMax` arm of `resolve_grid_track_size` always
/// applies `resolve_grid_inflexible_breadth` to its minimum, whose input,
/// [`crate::property::GridInflexibleBreadth`], cannot contain `Flex`.
/// There is no benefit in retaining a second computed type.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedGridTrackBreadth {
    /// Absolutized length in px.
    Px(f32),
    /// Percentage — retain the authored number.
    Percent(f32),
    /// `<flex>` (`fr`) — retain the authored number (equivalent to `<number>`;
    /// no absolutization needed).
    Flex(f32),
    /// `min-content`.
    MinContent,
    /// `max-content`.
    MaxContent,
    /// `auto`.
    Auto,
    /// A percentage with an absolute-length offset, resolved against the
    /// grid container's content box at used-value time.
    Calc(CalcLengthPercentage),
}

/// Computed `<track-size>` (CSS Grid Layout Module Level 1 §7.2.1).
/// The computed counterpart of [`crate::property::GridTrackSize`]; only
/// `Length`-based payloads change, becoming [`ComputedGridTrackBreadth`] or
/// [`ComputedLengthPercentage`] after absolutization.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedGridTrackSize {
    /// Bare `<track-breadth>`.
    Breadth(ComputedGridTrackBreadth),
    /// `minmax( <inflexible-breadth>, <track-breadth> )` — both sides use the same
    /// type, as explained in the [`ComputedGridTrackBreadth`] documentation.
    MinMax(ComputedGridTrackBreadth, ComputedGridTrackBreadth),
    /// `fit-content( <length-percentage> )`.
    FitContent(ComputedLengthPercentage),
}

/// Computed `repeat()` — the computed counterpart of
/// [`crate::property::GridTrackRepeat`]. `count` (`<integer>`/`auto-fill`/
/// `auto-fit`) and `line_names` (`<custom-ident>` only) contain no lengths,
/// so they reuse their specified-layer types
/// ([`crate::property::GridRepeatCount`] / `Vec<Vec<SmolStr>>`).
#[derive(Clone, Debug, PartialEq)]
pub struct ComputedGridTrackRepeat {
    /// Repeat count — reuse the specified-layer type because it has no lengths.
    pub count: GridRepeatCount,
    /// Interleaved line names — unchanged from the specified layer.
    pub line_names: Vec<Vec<SmolStr>>,
    /// Sequence of absolutized track-sizing functions.
    pub tracks: Vec<ComputedGridTrackSize>,
}

/// Computed track-list component — the computed counterpart of
/// [`crate::property::GridTrackListComponent`].
#[derive(Clone, Debug, PartialEq)]
pub enum ComputedGridTrackListComponent {
    /// A single track-sizing function.
    Size(ComputedGridTrackSize),
    /// `repeat()`.
    Repeat(ComputedGridTrackRepeat),
}

/// Computed track list — counterpart of [`crate::property::GridTrackList`].
#[derive(Clone, Debug, PartialEq)]
pub struct ComputedGridTrackList {
    /// Interleaved line names — unchanged from the specified layer.
    pub line_names: Vec<Vec<SmolStr>>,
    /// Sequence of absolutized track-list components.
    pub components: Vec<ComputedGridTrackListComponent>,
}

/// Computed `grid-template-columns` / `grid-template-rows`.
///
/// CSS Grid Layout Module Level 1 §7.2: "Computed value: the keyword `none`
/// or a computed track list" — computed counterpart of
/// [`crate::property::GridTemplateTracks`], with `Arc` for the same reason
/// (see [`crate::property::GridTemplateTracks`]).
#[derive(Clone, Debug, PartialEq)]
pub enum ComputedGridTemplateTracks {
    /// `none` — the specified initial value.
    None,
    /// Absolutized track list.
    List(Arc<ComputedGridTrackList>),
}

/// Shared computed-layer `Arc` for the `grid-auto-columns` / `grid-auto-rows`
/// specified initial value (`auto`). This is the computed counterpart of
/// [`crate::property::initial_grid_auto_track_list`], avoiding per-node allocation.
pub(crate) fn initial_computed_grid_auto_track_list() -> Arc<Vec<ComputedGridTrackSize>> {
    static INITIAL: std::sync::OnceLock<Arc<Vec<ComputedGridTrackSize>>> =
        std::sync::OnceLock::new();
    INITIAL
        .get_or_init(|| {
            Arc::new(vec![ComputedGridTrackSize::Breadth(
                ComputedGridTrackBreadth::Auto,
            )])
        })
        .clone()
}

/// Computed `line-height`.
///
/// # Primary source (§ title + anchor)
///
/// CSS Inline 3 §5.1 "Line Spacing: the line-height property"
/// (<https://www.w3.org/TR/css-inline-3/#propdef-line-height>) specifies in its
/// property definition table:
///
/// > Value: normal | `<number [0,∞]>` | `<length-percentage [0,∞]>`
/// > Percentages: computed relative to 1em
/// > Computed value: the specified keyword, a number, or a computed `<length>`
/// > value
///
/// Thus **percentages do not exist in the computed layer**: a `<percentage>`
/// is relative to 1em, the element's own computed font-size (CSS Values 4 §6.1.1,
/// `em`, <https://www.w3.org/TR/css-values-4/#em>: "Equal to the computed value
/// of the font-size property of the element on which it is used."). It is
/// therefore absolutized at computed-value time. The absence of a `Percent`
/// variant matches the three forms in the spec's Computed value row one-to-one.
///
/// Retaining [`Number`](Self::Number) as a number in the computed layer is an
/// important spec distinction: children inherit the number and multiply it by
/// **their own** font-size.
///
/// For the choice not to use `#[non_exhaustive]` and its trade-off, see the
/// [module doc](crate::resolve).
///
/// ```
/// use raikiri_style::{ComputedLength, ComputedLineHeight, ResolveContext, resolve_line_height};
/// use raikiri_style::property::{Length, LineHeight};
///
/// let ctx = ResolveContext::initial();
/// let font_size = ComputedLength(20.0);
///
/// // Absolutize `<percentage>` against this element's computed font-size.
/// let lh = resolve_line_height(LineHeight::Length(Length::Percent(150.0)), font_size, None, &ctx);
/// assert_eq!(lh, ComputedLineHeight::Length(ComputedLength(30.0)));
///
/// // Pass `<number>` through (a child multiplies it by its own font-size).
/// let n = resolve_line_height(LineHeight::Number(1.5), font_size, None, &ctx);
/// assert_eq!(n, ComputedLineHeight::Number(1.5));
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedLineHeight {
    /// The `normal` keyword remains a keyword in the computed layer; paint
    /// resolves it using font metrics.
    Normal,
    /// `<number>` — a unitless multiplier that remains a number when computed.
    Number(f32),
    /// Absolutized `<length>`.
    Length(ComputedLength),
}

/// Computed `tab-size`.
///
/// # Primary source (§ title + anchor)
///
/// CSS Text Module Level 3 §4.2 "Tab Character Size: the tab-size property"
/// (<https://www.w3.org/TR/css-text-3/#tab-size-property>) propdef table:
///
/// > Value: `<number [0,∞]> | <length [0,∞]>`
/// > Initial: 8
/// > Percentages: N/A
/// > Computed value: the specified number or absolute length
///
/// [`Number`](Self::Number) remains a number in the computed layer for the
/// same reason as [`ComputedLineHeight::Number`]. The spec says "A `<number>`
/// represents the measure as a multiple of the advance width of the space
/// character ... of the nearest block container ancestor". Resolution using
/// font metrics is left to a downstream text-layout consumer that this crate
/// does not yet have (see [`crate::property::TabSize`]).
///
/// For the choice not to use `#[non_exhaustive]` and its trade-off, see the
/// [module doc](crate::resolve).
///
/// ```
/// use raikiri_style::{ComputedLength, ComputedTabSize, ResolveContext, resolve_tab_size};
/// use raikiri_style::property::{Length, TabSize};
///
/// let ctx = ResolveContext::initial();
/// let font_size = ComputedLength(20.0);
///
/// // Absolutize `<length>` against this element's computed font-size.
/// let ts = resolve_tab_size(TabSize::Length(Length::Em(2.0)), font_size, None, &ctx);
/// assert_eq!(ts, ComputedTabSize::Length(ComputedLength(40.0)));
///
/// // Pass `<number>` through (downstream uses its own font metrics).
/// let n = resolve_tab_size(TabSize::Number(4.0), font_size, None, &ctx);
/// assert_eq!(n, ComputedTabSize::Number(4.0));
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedTabSize {
    /// `<number>` — remains a number in the computed layer.
    Number(f32),
    /// Absolutized `<length>`.
    Length(ComputedLength),
}

/// Computed `border-spacing` — two absolute lengths.
///
/// # Primary source (§ title + anchor)
///
/// CSS Tables 3 §6.1 "Separated borders: the border-spacing property"
/// (<https://www.w3.org/TR/css-tables-3/#border-spacing-property>)
/// propdef table:
///
/// > Value: `<length>{1,2}`
/// > Initial: 0
/// > Percentages: N/A
/// > Computed value: two absolute lengths
///
/// Both axes are [`ComputedLength`] values (absolute lengths in px), in the
/// same horizontal / vertical order as specified-layer [`BorderSpacingValue`].
///
/// For the choice not to use `#[non_exhaustive]` and its trade-off, see the
/// [module doc](crate::resolve).
///
/// ```
/// use raikiri_style::{ComputedBorderSpacing, ComputedLength, ResolveContext, resolve_border_spacing};
/// use raikiri_style::property::{BorderSpacingValue, Length};
///
/// let ctx = ResolveContext::initial();
/// let font_size = ComputedLength(20.0);
///
/// // Absolutize each component against this element's computed font-size.
/// let specified = BorderSpacingValue::new(Length::Em(1.0), Length::Px(5.0));
/// let computed = resolve_border_spacing(specified, font_size, None, &ctx);
/// assert_eq!(
///     computed,
///     ComputedBorderSpacing { horizontal: ComputedLength(20.0), vertical: ComputedLength(5.0) }
/// );
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComputedBorderSpacing {
    /// Horizontal (inline-axis) spacing — absolutized.
    pub horizontal: ComputedLength,
    /// Vertical (block-axis) spacing — absolutized.
    pub vertical: ComputedLength,
}

impl ComputedBorderSpacing {
    /// CSSOM serialization of the computed value.
    ///
    /// CSSOM §2.1 "Serializing CSS Values"
    /// (<https://drafts.csswg.org/cssom/#serializing-css-values>):
    /// "If component values can be omitted or replaced with a shorter
    /// representation without changing the meaning of the value,
    /// omit/replace them." Omit the second component when both axes are equal.
    /// WPT `border-spacing-computed.html` checks the shortest serialization:
    /// `"0"` becomes `"0px"`, not `"0px 0px"`.
    pub fn serialized(&self) -> String {
        let h = self.horizontal.px();
        let v = self.vertical.px();
        if h == v {
            format!("{}px", h)
        } else {
            format!("{}px {}px", h, v)
        }
    }
}

/// Computed `border-*` (width / style / color for one side).
///
/// Its shape matches specified-layer [`Border`], except `width` becomes
/// [`ComputedLength`]. `style` and `color` retain their specified keywords in
/// the computed layer (paint resolves [`BorderColor::CurrentColor`] at used-value
/// time).
///
/// # Primary source (§ title + anchor)
///
/// CSS Backgrounds 3 §3.3 "Line Thickness: the border-width properties"
/// (<https://www.w3.org/TR/css-backgrounds-3/#border-width>) propdef table:
///
/// - "Value: `<line-width>`" (`<line-width> = <length [0,∞]> | thin | medium |
///   thick`): no `<percentage>` in the grammar, so [`ComputedLength`] suffices.
/// - "Computed value: absolute length, snapped as a border width; **zero if the
///   border style is `none` or `hidden`**": style gating is required in the
///   **computed layer**, and `resolve_border` implements it. Snapping to device
///   pixels is not implemented and is outside this module's scope.
///
/// This type uses `#[non_exhaustive]` (see the module doc) so future fields,
/// such as integrated `border-image-*` cascade values, can be added without
/// breaking source compatibility. Specified-layer [`Border`] makes the same
/// choice.
///
/// ```
/// use raikiri_style::{ComputedLength, ResolveContext, SpecifiedValues, resolve_border};
/// use raikiri_style::property::BorderStyle;
///
/// let ctx = ResolveContext::initial();
/// // Initial specified-layer border (the computed initial width is 0px).
/// let initial = SpecifiedValues::initial().border.top;
///
/// // The specified `medium` border-width is 3px. CSS Backgrounds 3 §3.3 says
/// // "The thin, medium, and thick keywords are equivalent to 1px, 3px, and 5px,
/// // respectively." This is normative, not a UA choice. `medium` font-size is
/// // UA-dependent instead (CSS Fonts 4 §2.5.1 "Absolute Size Keyword Mapping").
/// // Since the initial border-style is `none`, its computed width is still 0px.
/// assert_eq!(
///     resolve_border(initial, ComputedLength(20.0), None, &ctx).width(),
///     ComputedLength::ZERO,
/// );
///
/// // With a visible style, the specified width is absolutized unchanged.
/// let mut specified = initial;
/// specified.style = BorderStyle::Solid;
/// let computed = resolve_border(specified, ComputedLength(20.0), None, &ctx);
/// assert_eq!(computed.width(), ComputedLength(3.0));
/// // Pass the specified style and color keywords through.
/// assert_eq!(computed.style(), specified.style);
/// assert_eq!(computed.color, specified.color);
/// // Calls to `computed.style()` and reads of `computed.color` also serve as
/// // a non-vacuous control for the write-path check below.
/// ```
///
/// # Compile-fail check: no public write path
///
/// Both `width` and `style` have `pub(crate)` visibility (see their field docs).
/// A prose-only assertion that this restriction persists could silently regress,
/// for example after a rename. We reuse the technique documented for the
/// `value` field of [`crate::rule::Declaration`].
///
/// `ComputedBorder` already has `#[non_exhaustive]`. Struct literals and `..base`
/// updates **cannot isolate** field visibility: they always fail with `E0639`
/// due to non-exhaustiveness, even if both fields become `pub`. This is the
/// vacuous-check risk noted in the `Declaration` documentation, except that
/// non-exhaustiveness is already present here rather than a future possibility.
/// We therefore use no struct-literal fence.
///
/// Instead, assign directly to a value **owned** by the caller and returned by
/// `resolve_border`. That function returns a value, not a reference (see the
/// main doctest above). Thus the confounding `E0594` failure described for
/// `Declaration` cannot occur: `declarations()` returns `&[_]`, so without a
/// `.clone()`, assignment always fails as a write through an immutable reference.
/// Here no borrow intervenes; each assignment's success depends only on the
/// visibility of its own field:
///
/// ```compile_fail
/// use raikiri_style::{ComputedLength, ResolveContext, SpecifiedValues, resolve_border};
///
/// let ctx = ResolveContext::initial();
/// let specified = SpecifiedValues::initial().border.top;
/// let mut computed = resolve_border(specified, ComputedLength(20.0), None, &ctx);
/// computed.width = ComputedLength(999.0);
/// ```
///
/// ```compile_fail
/// use raikiri_style::property::BorderStyle;
/// use raikiri_style::{ComputedLength, ResolveContext, SpecifiedValues, resolve_border};
///
/// let ctx = ResolveContext::initial();
/// let specified = SpecifiedValues::initial().border.top;
/// let mut computed = resolve_border(specified, ComputedLength(20.0), None, &ctx);
/// computed.style = BorderStyle::Solid;
/// ```
///
/// # Non-vacuous control for non-visibility parts of the two fences
///
/// We do not add another control doctest. The main doctest above already uses
/// the same ingredients (`resolve_border` / `SpecifiedValues::initial` /
/// `ComputedLength` / `BorderStyle`). It compiles while calling `.width()` and
/// `.style()` and directly reading the `pub` `color` field (`computed.color` /
/// `specified.color`). If these ingredients drift through renaming or a shape
/// change, that ordinary doctest fails first, exposing a vacuous compile-fail
/// fence above.
///
/// This control cannot detect a change where `resolve_border` returns a
/// reference instead of a value: `.width()` and `.color` compile for either
/// return type. If that change coincides with wider visibility of width/style,
/// both fences would still fail with `E0594` and become vacuous. Revisit this
/// documentation if `resolve_border`'s return type changes.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComputedBorder {
    /// Absolutized border width.
    ///
    /// When `style` is [`BorderStyle::None`] or [`BorderStyle::Hidden`],
    /// [`resolve_border`] always sets this field to `ComputedLength::ZERO`
    /// (the propdef's style gating). `pub(crate)` prevents outside callers from
    /// breaking that invariant by writing directly; [`Self::width`] is the
    /// public read-only accessor.
    pub(crate) width: ComputedLength,
    /// `border-*-style` — the specified keyword remains when computed.
    ///
    /// Restrict writes along with `width` via `pub(crate)`; only the read-only
    /// accessor [`Self::style`] is public.
    pub(crate) style: BorderStyle,
    /// `border-*-color` — retain `currentcolor` in the computed layer;
    /// paint resolves it at used-value time.
    pub color: BorderColor,
}

impl ComputedBorder {
    /// Read-only accessor for the absolutized border width.
    ///
    /// Always `ComputedLength::ZERO` if [`Self::style`] is
    /// [`BorderStyle::None`] or [`BorderStyle::Hidden`], as enforced by `resolve_border`.
    pub fn width(&self) -> ComputedLength {
        self.width
    }

    /// Read-only accessor for the computed `border-*-style` value.
    pub fn style(&self) -> BorderStyle {
        self.style
    }

    /// The same border with no line: width 0 and style `none`, keeping the
    /// colour. Used to draw the side of a sliced box that continues elsewhere.
    #[must_use]
    pub fn without_line(&self) -> Self {
        Self {
            width: ComputedLength::ZERO,
            style: BorderStyle::None,
            color: self.color,
        }
    }
}

/// Computed value of one `text-shadow` entry.
///
/// CSS Text Decoration Module Level 3 §4
/// <https://www.w3.org/TR/css-text-decor-3/#text-shadow-property> defines the
/// computed value as "a list, each item consisting of three absolute lengths
/// plus a computed color". The three lengths (`offset_x`/`offset_y`/
/// `blur_radius`) from specified-layer [`TextShadowItem`] ([`crate::property`])
/// become [`ComputedLength`]. `color` behaves like
/// [`ComputedBorder::color`]: paint handles used-value resolution (see
/// [`TextShadowColor`]).
///
/// Use `#[non_exhaustive]` as for sibling [`ComputedBorder`], so future fields
/// can be added without a breaking change.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComputedTextShadow {
    /// Absolutized `offset-x`.
    pub offset_x: ComputedLength,
    /// Absolutized `offset-y`.
    pub offset_y: ComputedLength,
    /// Absolutized `blur-radius`; if omitted, its specified-layer value was
    /// eagerly set to `Length::Px(0.0)` (see [`TextShadowItem`]), yielding `ComputedLength::ZERO`.
    pub blur_radius: ComputedLength,
    /// `<color>` — retain `currentcolor` in the computed layer; paint handles
    /// used-value resolution (see [`TextShadowColor`]).
    pub color: TextShadowColor,
}

/// Shared computed-layer Arc for an empty `text-shadow` list (`none`):
/// counterpart of [`crate::property::empty_text_shadow_list`], using the same
/// `OnceLock` shared-slot pattern to avoid per-node allocations.
/// The specified layer (`Arc<Vec<TextShadowItem>>`) and computed layer
/// (`Arc<Vec<ComputedTextShadow>>`) need separate slots because phase 3 changes
/// the type while absolutizing [`Length`] to [`ComputedLength`].
pub(crate) fn empty_computed_text_shadow_list() -> Arc<Vec<ComputedTextShadow>> {
    static EMPTY: OnceLock<Arc<Vec<ComputedTextShadow>>> = OnceLock::new();
    EMPTY.get_or_init(|| Arc::new(Vec::new())).clone()
}

/// Absolutize a specified [`TextShadowItem`] into [`ComputedTextShadow`]
/// (**phase 3**, using this node's basis).
///
/// All three lengths are `<length>` without percentages (see [`TextShadowItem`]).
/// Delegate to [`resolve_length`], not percentage-aware
/// [`resolve_length_percentage`]. [`resolve_length_or_normal`] likewise delegates
/// the `<length>` components of `letter-spacing`/`word-spacing` to
/// [`resolve_length`] for the same reason. Pass through `color`, which contains
/// no length.
pub(crate) fn resolve_text_shadow_length(
    specified: TextShadowLength,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLength {
    match specified {
        TextShadowLength::Length(length) => resolve_length(length, font_size, own_line_height, ctx),
        TextShadowLength::Calc { px, em } => ComputedLength(px + em * font_size.px()),
    }
}

#[doc(hidden)]
pub fn resolve_text_shadow_item(
    specified: TextShadowItem,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedTextShadow {
    let blur_radius =
        resolve_text_shadow_length(specified.blur_radius, font_size, own_line_height, ctx);
    let blur_radius = if matches!(specified.blur_radius, TextShadowLength::Calc { .. }) {
        ComputedLength(blur_radius.px().max(0.0))
    } else {
        blur_radius
    };
    ComputedTextShadow {
        offset_x: resolve_text_shadow_length(specified.offset_x, font_size, own_line_height, ctx),
        offset_y: resolve_text_shadow_length(specified.offset_y, font_size, own_line_height, ctx),
        blur_radius,
        color: specified.color,
    }
}

/// **Lift** one inherited computed `text-shadow` item into specified form
/// to seed inheritance.
///
/// As with [`lift_length_or_normal`], this is lossless and idempotent:
/// [`resolve_length`]'s `Px` arm is the identity, so running the lifted value
/// through phase 3 again does not apply anything twice. Pass through `color`,
/// which contains no length.
#[doc(hidden)]
pub fn lift_text_shadow_item(computed: ComputedTextShadow) -> TextShadowItem {
    TextShadowItem {
        offset_x: TextShadowLength::Length(Length::Px(computed.offset_x.0)),
        offset_y: TextShadowLength::Length(Length::Px(computed.offset_y.0)),
        blur_radius: TextShadowLength::Length(Length::Px(computed.blur_radius.0)),
        color: computed.color,
    }
}

/// Computed `border-radius`. Absolutize lengths to px and retain percentages,
/// and the percentage of a mixed-unit `calc()`, until used-value layout.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComputedBorderRadius {
    /// Top-left corner radius.
    pub top_left: crate::property::CornerRadius<ComputedLengthPercentageOrCalc>,
    /// Top-right corner radius.
    pub top_right: crate::property::CornerRadius<ComputedLengthPercentageOrCalc>,
    /// Bottom-right corner radius.
    pub bottom_right: crate::property::CornerRadius<ComputedLengthPercentageOrCalc>,
    /// Bottom-left corner radius.
    pub bottom_left: crate::property::CornerRadius<ComputedLengthPercentageOrCalc>,
    /// The computed `corner-*-shape` of the top left, top right, bottom
    /// right and bottom left corners (CSS Borders 4 §5.1), which shape the
    /// curve within each corner's radii.
    pub shape: [crate::property::CornerShape; 4],
}

impl ComputedBorderRadius {
    /// Fill all corners with the same computed length.
    pub fn all(value: ComputedLength) -> Self {
        let value = ComputedLengthPercentageOrCalc::Px(value.0);
        Self {
            top_left: value.into(),
            top_right: value.into(),
            bottom_right: value.into(),
            bottom_left: value.into(),
            shape: [crate::property::CornerShape::Round; 4],
        }
    }

    /// Build a radius from the four physical corner values.
    pub fn corners<T: Into<ComputedLengthPercentageOrCalc>>(
        top_left: T,
        top_right: T,
        bottom_right: T,
        bottom_left: T,
    ) -> Self {
        let values = [top_left, top_right, bottom_right, bottom_left].map(Into::into);
        Self::elliptical(values, values)
    }

    /// Build four corners from independent horizontal and vertical axes.
    pub fn elliptical<T: Into<ComputedLengthPercentageOrCalc>>(
        horizontal: [T; 4],
        vertical: [T; 4],
    ) -> Self {
        let [h0, h1, h2, h3] = horizontal.map(Into::into);
        let [v0, v1, v2, v3] = vertical.map(Into::into);
        Self {
            top_left: crate::property::CornerRadius::new(h0, v0),
            top_right: crate::property::CornerRadius::new(h1, v1),
            bottom_right: crate::property::CornerRadius::new(h2, v2),
            bottom_left: crate::property::CornerRadius::new(h3, v3),
            shape: [crate::property::CornerShape::Round; 4],
        }
    }

    /// Resolve clockwise corner pairs against the border-box width and height.
    ///
    /// Percentages, including the percentage of a `calc()`, use their
    /// corresponding axis. CSS Backgrounds 3 §4.5
    /// scales every radius by the same factor when adjacent corners exceed
    /// an edge. A zero on either axis makes that corner square. Negative or
    /// non-finite dimensions and radii are treated as zero.
    pub fn used(&self, width: f32, height: f32) -> [[f32; 2]; 4] {
        let finite_non_negative = |value: f64| {
            if value.is_finite() {
                value.max(0.0)
            } else {
                0.0
            }
        };
        let width = finite_non_negative(width as f64);
        let height = finite_non_negative(height as f64);
        let axis = |value: ComputedLengthPercentageOrCalc, reference: f64| {
            finite_non_negative(match value {
                ComputedLengthPercentageOrCalc::Px(px) => px as f64,
                ComputedLengthPercentageOrCalc::Percent(percent) => {
                    reference * percent as f64 / 100.0
                }
                ComputedLengthPercentageOrCalc::Calc(calc) => {
                    calc.px as f64 + reference * calc.percent as f64 / 100.0
                }
            })
        };
        let radii = [
            self.top_left,
            self.top_right,
            self.bottom_right,
            self.bottom_left,
        ]
        .map(|corner| {
            let x = axis(corner.horizontal, width);
            let y = axis(corner.vertical, height);
            if x == 0.0 || y == 0.0 {
                [0.0; 2]
            } else {
                [x, y]
            }
        });
        let scale = [
            (width, radii[0][0] + radii[1][0]),
            (width, radii[3][0] + radii[2][0]),
            (height, radii[0][1] + radii[3][1]),
            (height, radii[1][1] + radii[2][1]),
        ]
        .into_iter()
        .fold(1.0_f64, |scale, (edge, sum)| {
            if sum > 0.0 {
                scale.min(edge / sum)
            } else {
                scale
            }
        });
        radii.map(|[x, y]| [(x * scale) as f32, (y * scale) as f32])
    }
}

/// One computed `box-shadow` entry.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComputedBoxShadowItem {
    /// Absolutized horizontal offset.
    pub offset_x: ComputedLength,
    /// Absolutized vertical offset.
    pub offset_y: ComputedLength,
    /// Absolutized blur radius.
    pub blur_radius: ComputedLength,
    /// Absolutized spread distance.
    pub spread_radius: ComputedLength,
    /// Color; retain `currentcolor` until the used-value layer.
    pub color: TextShadowColor,
    /// Whether the shadow is painted inside the border box (`inset`).
    pub inset: bool,
}

/// Computed `overflow-clip-margin` (CSS Overflow 4 §3.2): the box keyword
/// and the absolute outset from that box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComputedOverflowClipMargin {
    /// `content-box`, `padding-box` or `border-box`; `None` when omitted
    /// (see [`crate::property::OverflowClipMargin::visual_box`]).
    pub visual_box: Option<crate::property::VisualBox>,
    /// The outset in CSS px, negative for an inset.
    pub offset: ComputedLength,
}

impl ComputedOverflowClipMargin {
    /// The initial value, `0px`.
    pub const INITIAL: Self = Self {
        visual_box: None,
        offset: ComputedLength::ZERO,
    };
}

/// Computed `outline` (CSS Basic User Interface Module Level 3 §4).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComputedOutline {
    /// Absolutized outline width; zero if the style is `none` or `hidden`.
    pub(crate) width: ComputedLength,
    /// Outline style.
    pub(crate) style: OutlineStyle,
    /// Outline color (`invert`, `currentcolor`, or a resolved `<color>`).
    pub color: OutlineColor,
}

impl ComputedOutline {
    /// Return the absolutized outline width.
    pub fn width(&self) -> ComputedLength {
        self.width
    }

    /// Return the outline style.
    pub fn style(&self) -> OutlineStyle {
        self.style
    }
}

/// One computed `transform` function (the computed counterpart of
/// [`crate::property::TransformFunction`] from CSS Transforms Level 1 §9.1).
/// Absolutize only the length component of each `<length-percentage>` slot;
/// retain percentages symbolically.
///
/// CSS Transforms Level 1 §4 "The transform property"
/// <https://www.w3.org/TR/css-transforms-1/#transform-property> defines the
/// computed value as "as specified, but with lengths made absolute". The six
/// `<number>` slots in `matrix()` and the `<angle>` slots in `rotate()`/`skew()`/
/// `skewX()`/`skewY()` need no such conversion: numbers are already resolved,
/// while the spec does not normalize those angles. Only the lengths in
/// `translate()`/`translateX()`/`translateY()` are affected, becoming either
/// `ComputedLengthPercentage::Px` or `Percent`. This is the same partial
/// absolutization as `ComputedCssPosition` for `background-position` and
/// `object-position`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComputedTransformFunction {
    /// `matrix(<number>{6})` — all six coefficients remain `<number>`.
    Matrix([f32; 6]),
    /// `translate(<length-percentage>, <length-percentage>)` — absolutize each
    /// axis, keeping the percentage of a mixed `calc()`.
    Translate(
        ComputedLengthPercentageOrCalc,
        ComputedLengthPercentageOrCalc,
    ),
    /// `translateX(<length-percentage>)` — absolutized.
    TranslateX(ComputedLengthPercentageOrCalc),
    /// `translateY(<length-percentage>)` — absolutized.
    TranslateY(ComputedLengthPercentageOrCalc),
    /// `scale(<number>, <number>)` — retain `<number>`.
    Scale(f32, f32),
    /// `scaleX(<number>)`.
    ScaleX(f32),
    /// `scaleY(<number>)`.
    ScaleY(f32),
    /// `rotate(<angle>)` — retain `<angle>` without normalization.
    Rotate(Angle),
    /// `skew(<angle>, <angle>)`.
    Skew(Angle, Angle),
    /// `skewX(<angle>)`.
    SkewX(Angle),
    /// `skewY(<angle>)`.
    SkewY(Angle),
    /// Where the offset transform of `offset-path` applies (CSS Transforms
    /// Level 2 §6). It depends on the containing block, so the painter
    /// works it out from the element's `offset-*` values and layout; on
    /// its own it is the identity.
    OffsetPath,
}

impl ComputedTransformFunction {
    /// The offset a `translate()`, `translateX()` or `translateY()` moves a
    /// `width` by `height` box by, with percentages resolved against that
    /// box (CSS Transforms 1 §6), or `None` for any other function.
    pub fn translation(self, width: f64, height: f64) -> Option<(f64, f64)> {
        match self {
            Self::Translate(x, y) => Some((x.resolve_signed(width), y.resolve_signed(height))),
            Self::TranslateX(x) => Some((x.resolve_signed(width), 0.0)),
            Self::TranslateY(y) => Some((0.0, y.resolve_signed(height))),
            _ => None,
        }
    }

    /// Whether the function translates by a percentage of the box.
    pub fn translates_by_percent(self) -> bool {
        match self {
            Self::Translate(x, y) => x.has_percent() || y.has_percent(),
            Self::TranslateX(v) | Self::TranslateY(v) => v.has_percent(),
            _ => false,
        }
    }
}

/// Shared computed-layer Arc for an empty `transform` list (`none`). The empty list
/// represents `none`, as in [`crate::property::empty_transform_list`].
pub(crate) fn empty_computed_transform_list() -> Arc<Vec<ComputedTransformFunction>> {
    static EMPTY: OnceLock<Arc<Vec<ComputedTransformFunction>>> = OnceLock::new();
    EMPTY.get_or_init(|| Arc::new(Vec::new())).clone()
}

/// Absolutize one `transform` function against this node's font-size and
/// line-height. Convert only the length side of `<length-percentage>` slots to
/// `Px`; retain their percentage side as `Percent`.
#[doc(hidden)]
pub fn resolve_transform_function(
    specified: TransformFunction,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedTransformFunction {
    match specified {
        TransformFunction::Matrix(m) => ComputedTransformFunction::Matrix(m),
        TransformFunction::Translate(tx, ty) => ComputedTransformFunction::Translate(
            resolve_length_percentage_or_calc(tx, font_size, own_line_height, ctx),
            resolve_length_percentage_or_calc(ty, font_size, own_line_height, ctx),
        ),
        TransformFunction::TranslateX(v) => ComputedTransformFunction::TranslateX(
            resolve_length_percentage_or_calc(v, font_size, own_line_height, ctx),
        ),
        TransformFunction::TranslateY(v) => ComputedTransformFunction::TranslateY(
            resolve_length_percentage_or_calc(v, font_size, own_line_height, ctx),
        ),
        TransformFunction::Scale(x, y) => ComputedTransformFunction::Scale(x, y),
        TransformFunction::ScaleX(v) => ComputedTransformFunction::ScaleX(v),
        TransformFunction::ScaleY(v) => ComputedTransformFunction::ScaleY(v),
        TransformFunction::Rotate(a) => ComputedTransformFunction::Rotate(a),
        TransformFunction::Skew(ax, ay) => ComputedTransformFunction::Skew(ax, ay),
        TransformFunction::SkewX(a) => ComputedTransformFunction::SkewX(a),
        TransformFunction::SkewY(a) => ComputedTransformFunction::SkewY(a),
    }
}

/// Shared computed-layer Arc for an empty `box-shadow` list (`none`).
pub(crate) fn empty_computed_box_shadow_list() -> Arc<Vec<ComputedBoxShadowItem>> {
    static EMPTY: OnceLock<Arc<Vec<ComputedBoxShadowItem>>> = OnceLock::new();
    EMPTY.get_or_init(|| Arc::new(Vec::new())).clone()
}

/// Absolutize each `border-radius` corner against this node's font-size and line-height.
#[doc(hidden)]
pub fn resolve_border_radius(
    specified: BorderRadius,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedBorderRadius {
    let resolve_corner = |value: LengthPercentageOrCalc| {
        resolve_non_negative_length_percentage_or_calc(value, font_size, own_line_height, ctx)
    };
    ComputedBorderRadius {
        top_left: specified.top_left.map(resolve_corner),
        top_right: specified.top_right.map(resolve_corner),
        bottom_right: specified.bottom_right.map(resolve_corner),
        bottom_left: specified.bottom_left.map(resolve_corner),
        shape: [crate::property::CornerShape::Round; 4],
    }
}

/// Absolutize one `box-shadow` entry against this node's font-size and line-height.
#[doc(hidden)]
pub fn resolve_box_shadow_item(
    specified: BoxShadowItem,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedBoxShadowItem {
    ComputedBoxShadowItem {
        offset_x: resolve_length(specified.offset_x, font_size, own_line_height, ctx),
        offset_y: resolve_length(specified.offset_y, font_size, own_line_height, ctx),
        blur_radius: resolve_length(specified.blur_radius, font_size, own_line_height, ctx),
        spread_radius: resolve_length(specified.spread_radius, font_size, own_line_height, ctx),
        color: specified.color,
        inset: specified.inset,
    }
}

/// Absolutize `outline` width (CSS Basic User Interface Module Level 3
/// §4.2). Its computed value is zero for `none` or `hidden` styles; only with a
/// visible style is the specified width absolutized.
#[doc(hidden)]
pub fn resolve_outline(
    specified: Outline,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedOutline {
    ComputedOutline {
        width: if matches!(specified.style, OutlineStyle::None | OutlineStyle::Hidden) {
            ComputedLength::ZERO
        } else {
            resolve_length(specified.width, font_size, own_line_height, ctx)
        },
        style: specified.style,
        color: specified.color,
    }
}

// ---------------------------------------------------------------------------
// ResolveContext
// ---------------------------------------------------------------------------

/// Document-global reference values needed for absolutization.
///
/// These are the `rem` basis (the root element's computed font-size) and the
/// `rlh` basis (the root element's computed line-height converted to an absolute
/// length by [`used_line_height_length`], or `None` if `normal` cannot be
/// resolved). The second basis was added later.
///
/// # Primary source (§ title + anchor)
///
/// CSS Values 4 §6.1.1 "Font-relative Lengths"
/// (<https://www.w3.org/TR/css-values-4/#rem>): `rem` — "Equal to the computed
/// value of the em unit on the root element." /
/// (<https://www.w3.org/TR/css-values-4/#rlh>): `rlh` — "Equal to the value of
/// the lh unit on the root element."
///
/// `#[non_exhaustive]` (see the module doc) lets the struct gain fields
/// without breaking source compatibility. Downstream callers construct it via
/// [`ResolveContext::new`] or [`ResolveContext::with_root_line_height`].
///
/// **But `new` takes positional arguments, so this compatibility does not
/// extend to its constructor.** Adding `root_line_height` illustrates the
/// trade-off: rather than change `new`'s signature, we added
/// [`ResolveContext::with_root_line_height`] for callers who must set it.
/// `new` remains a thin wrapper with `root_line_height: None`. Follow the same
/// approach (another constructor or a builder, not a breaking signature change
/// to `new`) if a field is added later.
///
/// ```
/// use raikiri_style::{ComputedLength, ResolveContext};
///
/// // Before the root element's font-size is known, and for its own
/// // `font-size: Nrem`, use the initial-value basis.
/// assert_eq!(ResolveContext::initial().root_font_size, ComputedLength(16.0));
/// assert_eq!(
///     ResolveContext::new(ComputedLength(20.0)).root_font_size,
///     ComputedLength(20.0),
/// );
/// // `new` is a thin wrapper for existing callers that do not specify
/// // `root_line_height`; its `rlh` basis is always unresolved (`None`).
/// assert_eq!(ResolveContext::new(ComputedLength(20.0)).root_line_height, None);
/// assert_eq!(
///     ResolveContext::with_root_line_height(ComputedLength(20.0), Some(ComputedLength(24.0)))
///         .root_line_height,
///     Some(ComputedLength(24.0)),
/// );
/// ```
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
#[doc(hidden)]
pub struct ResolveContext {
    /// Root element's computed font-size: the `rem` basis.
    ///
    /// This [`ComputedLength`] stores an **absolutized computed `<length>`**;
    /// it can directly hold the result of `resolve_font_size`.
    pub root_font_size: ComputedLength,
    /// Root element's `lh` value: the `rlh` basis.
    ///
    /// An **absolutized length in px** derived by
    /// `used_line_height_length_or` from the root's computed line-height and
    /// font-size, with `normal` measured by a [`NormalLineHeight`], or `None`
    /// when `normal` was not measured. `None` reflects the same lack of font
    /// metrics in the style layer as [`ComputedLineHeight::Normal`] (also true
    /// of `cap`/`rcap`; see [`Length::Lh`]). Do not substitute zero or another
    /// fabricated ratio.
    ///
    /// [`Length::Lh`]: crate::property::Length::Lh
    pub root_line_height: Option<ComputedLength>,
    /// U+0030 advance of this element's selected font, used to resolve `ch`.
    ///
    /// `None` uses the CSS Values 4 fallback of half the font size. The
    /// font-size property uses the parent font's advance in its phase 2
    /// context; later properties use this element's advance.
    pub ch_advance: Option<ComputedLength>,
    /// Width of the viewport in CSS px: the basis of `vw` (and of `vi`,
    /// `vmin` and `vmax`).
    ///
    /// CSS Values 4 §6.1.2 "Viewport-percentage Lengths"
    /// (<https://www.w3.org/TR/css-values-4/#viewport-relative-lengths>):
    /// "The viewport-percentage lengths are relative to the size of the
    /// initial containing block". The constructors default it to the nominal
    /// print page box of [`MediaContext::print`]; set the actual size with
    /// [`Self::with_viewport`].
    ///
    /// [`MediaContext::print`]: crate::MediaContext::print
    pub viewport_width: f32,
    /// Height of the viewport in CSS px: the basis of `vh` (and of `vb`,
    /// `vmin` and `vmax`). See [`Self::viewport_width`].
    pub viewport_height: f32,
    /// Whether the root element's writing mode is vertical, so that its
    /// inline axis, the basis of `vi`, is the viewport's height and its
    /// block axis, the basis of `vb`, is the viewport's width.
    pub vertical_root: bool,
    /// Device pixels per CSS pixel for computed border widths and table spacing.
    ///
    /// `None` preserves fractional CSS-pixel lengths for output-neutral and
    /// vector consumers. A finite positive scale applies CSS Values 4's
    /// “snap a length as a border width” algorithm and quantizes table gaps,
    /// which may become zero. Invalid scales are
    /// ignored by [`Self::with_border_width_device_scale`].
    pub border_width_device_scale: Option<f32>,
    /// Whether this element's computed `color` is written in a modern color
    /// syntax (anything but hex, a named color, `rgb()`, `hsl()` and `hwb()`;
    /// see [`ComputedValues::color_modern`](crate::ComputedValues::color_modern)).
    ///
    /// A gradient with no `in <color-space>` clause and a `currentcolor` stop
    /// among legacy colors interpolates in Oklab if this is set and in sRGB
    /// otherwise, because that stop has the syntax of `color` (see
    /// [`GradientColorInterpolation::follows_current_color`]).
    pub current_color_modern: bool,
}

/// The viewport size [`ResolveContext`]'s constructors start from: the
/// nominal print page box of [`crate::MediaContext::print`].
const DEFAULT_VIEWPORT: (f32, f32) = {
    let media = crate::media::MediaContext::print();
    (media.viewport_width_px(), media.viewport_height_px())
};

impl ResolveContext {
    /// This context with the viewport, the basis of the viewport-percentage
    /// lengths, set to `width` × `height` CSS px.
    ///
    /// ```
    /// use raikiri_style::{ComputedLength, ResolveContext};
    ///
    /// let ctx = ResolveContext::initial().with_viewport(600.0, 800.0);
    /// assert_eq!((ctx.viewport_width, ctx.viewport_height), (600.0, 800.0));
    /// assert_eq!(ctx.root_font_size, ComputedLength(16.0));
    /// ```
    pub fn with_viewport(mut self, width: f32, height: f32) -> Self {
        self.viewport_width = width;
        self.viewport_height = height;
        self
    }

    /// Configure device-pixel quantization for computed border widths and table spacing.
    ///
    /// `device_pixels_per_css_pixel` is the raster output scale. At 1x, one
    /// CSS pixel maps to one device pixel; at 2x, two device pixels map to one
    /// CSS pixel. `None`, zero, negative, NaN, and infinite scales preserve
    /// fractional CSS-pixel lengths. Table gaps may become zero; border widths
    /// follow their separate minimum-pixel rule. A new scale requires resolving
    /// the original specified values again, rather than already computed lengths.
    pub fn with_border_width_device_scale(
        mut self,
        device_pixels_per_css_pixel: Option<f32>,
    ) -> Self {
        self.border_width_device_scale =
            device_pixels_per_css_pixel.filter(|scale| scale.is_finite() && *scale > 0.0);
        self
    }

    /// This context with the syntax of the element's computed `color` set:
    /// whether it is a modern one (see [`Self::current_color_modern`]).
    pub fn with_current_color_modern(mut self, modern: bool) -> Self {
        self.current_color_modern = modern;
        self
    }

    /// Set the U+0030 advance, in CSS px, used to resolve `ch`.
    pub fn with_ch_advance(mut self, advance: Option<ComputedLength>) -> Self {
        self.ch_advance = advance;
        self
    }

    /// This context with the root element's writing mode vertical or not.
    pub fn with_vertical_root(mut self, vertical: bool) -> Self {
        self.vertical_root = vertical;
        self
    }

    /// `length` in CSS px when it is a viewport-percentage length, `None`
    /// for any other unit.
    pub(crate) fn viewport_length(&self, length: Length) -> Option<f32> {
        let (width, height) = (self.viewport_width, self.viewport_height);
        // CSS Values 4 §6.1.2: `vi` and `vb` follow the root element's
        // inline and block axes.
        let (inline, block) = if self.vertical_root {
            (height, width)
        } else {
            (width, height)
        };
        let (basis, value) = match length.default_viewport() {
            Length::Vw(v) => (width, v),
            Length::Vh(v) => (height, v),
            Length::Vi(v) => (inline, v),
            Length::Vb(v) => (block, v),
            Length::Vmin(v) => (width.min(height), v),
            Length::Vmax(v) => (width.max(height), v),
            _ => return None,
        };
        VIEWPORT_READS.set(VIEWPORT_READS.get().saturating_add(1));
        Some(basis * value / 100.0)
    }

    /// Construct with the root element's computed font-size.
    ///
    /// `root_line_height` is unresolved (`None`); use
    /// [`Self::with_root_line_height`] when an `rlh` basis is needed. This thin
    /// wrapper preserves compatibility with callers whose trees have no `rlh`
    /// (see the struct doc's `#[non_exhaustive]` trade-off).
    pub fn new(root_font_size: ComputedLength) -> Self {
        Self {
            root_font_size,
            root_line_height: None,
            ch_advance: None,
            viewport_width: DEFAULT_VIEWPORT.0,
            viewport_height: DEFAULT_VIEWPORT.1,
            vertical_root: false,
            border_width_device_scale: None,
            current_color_modern: false,
        }
    }

    /// Construct with both the root element's computed font-size **and** its
    /// `rlh` basis.
    ///
    /// The caller must first absolutize `root_line_height` with
    /// `used_line_height_length`, passing `None` if the root's computed
    /// line-height is `normal` and cannot be resolved.
    pub fn with_root_line_height(
        root_font_size: ComputedLength,
        root_line_height: Option<ComputedLength>,
    ) -> Self {
        Self {
            root_font_size,
            root_line_height,
            ch_advance: None,
            viewport_width: DEFAULT_VIEWPORT.0,
            viewport_height: DEFAULT_VIEWPORT.1,
            vertical_root: false,
            border_width_device_scale: None,
            current_color_modern: false,
        }
    }

    /// Initial context used before the root element's computed font-size is known.
    ///
    /// `root_font_size` is the `font-size` initial value (16px), identical to
    /// [`crate::computed::ComputedValues::initial`]'s `font_size`.
    /// `root_line_height` is unresolved (`None`) too. Root line-height follows
    /// the same no-parent rule and uses its initial value (`normal`), which
    /// only a font measurer can resolve;
    /// [`crate::specified::SpecifiedValues::finalize_as_root_in_viewport_with`] sets it from
    /// one (see below).
    ///
    /// The root element's own **`font-size: Nrem`** also uses this basis.
    /// CSS Values 4 §6.1.1 "Font-relative Lengths"
    /// (<https://www.w3.org/TR/css-values-4/#font-relative-lengths>) says:
    /// "When used in the value of any font-* property on the element they refer
    /// to, the font-relative lengths resolve against the computed metrics of the
    /// parent element—or against the computed metrics corresponding to the
    /// initial values of the font and line-height properties, if the element has
    /// no parent." Thus the root uses the initial-value basis. That section
    /// applies an analogous rule to `lh`/`rlh`. See `resolve_line_height` for
    /// the canonical explanation of their asymmetry (`lh` is self-referential;
    /// `rlh` is a tree-global constant). In short, the root element's
    /// `line-height: 1lh` and `1rlh` both reduce to the initial `normal`
    /// line-height, so neither can be resolved.
    ///
    /// **This does not apply to box properties on the root** (such as `padding`).
    /// The cited rule only covers "any font-* property" and "the line-height
    /// property". `rem` in `padding: 2rem` and `rlh` in `padding: 1rlh` use the
    /// root's own computed font-size and line-height by their normal definitions.
    /// Hence phase 3 must use
    /// `ResolveContext::with_root_line_height(own font-size, own rlh basis)`
    /// rather than this initial context, even on the root. This is implemented
    /// by [`SpecifiedValues::finalize_as_root`].
    ///
    /// [`SpecifiedValues::finalize_as_root`]: crate::specified::SpecifiedValues::finalize_as_root
    pub fn initial() -> Self {
        Self {
            root_font_size: ComputedLength(INITIAL_FONT_SIZE_PX),
            root_line_height: None,
            ch_advance: None,
            viewport_width: DEFAULT_VIEWPORT.0,
            viewport_height: DEFAULT_VIEWPORT.1,
            vertical_root: false,
            border_width_device_scale: None,
            current_color_modern: false,
        }
    }
}

// ---------------------------------------------------------------------------
// Absolutization functions (specified → computed)
// ---------------------------------------------------------------------------

/// Convert `pt` to px: `1pt = 1/72in` and CSS defines `1in = 96px`, so `1pt = 96/72px = 4/3px`.
///
/// CSS Values 4 §6.2 "Absolute Lengths"
/// (<https://www.w3.org/TR/css-values-4/#absolute-lengths>): "All of the
/// absolute length units are compatible, and px is their canonical unit."
///
/// Write this as `v * 4.0 / 3.0`, multiplying first. f32 addition and
/// multiplication are not associative: "simplifying" it to `v * (4.0 / 3.0)`
/// changes the resulting f32 bit pattern. **Do not change this expression.**
///
/// (Previously, three bridge helpers in raikiri-dom's `layout.rs` (padding,
/// width-height, and margin) performed the same conversion from `Length::Pt(v)`
/// using `v * 4.0 / 3.0`. Their return wrappers differed:
/// `LengthPercentage`, `Dimension`, and `LengthPercentageAuto`. Bit-for-bit
/// consistency with them was another reason for this evaluation order. All
/// three arms were later removed when the bridge began taking computed-layer
/// types: pt has already become px in cascade phase 3 and never reaches the
/// bridge. There is no longer a cross-check target, but f32 non-associativity
/// independently justifies retaining this exact expression.)
fn pt_to_px(v: f32) -> f32 {
    v * 4.0 / 3.0
}

/// Convert `in` to px. CSS Values 4 §6.2 "Absolute Lengths"
/// (<https://www.w3.org/TR/css-values-4/#absolute-lengths>) conversion table, verbatim:
/// "1in = 2.54cm = 96px".
fn in_to_px(v: f32) -> f32 {
    v * 96.0
}

/// Convert `cm` to px. CSS Values 4 §6.2 conversion table: "1cm = 96px/2.54".
fn cm_to_px(v: f32) -> f32 {
    v * 96.0 / 2.54
}

/// Convert `mm` to px. CSS Values 4 §6.2 conversion table: "1mm = 1/10th of 1cm".
/// Go through [`cm_to_px`] as specified: the spec provides no direct px
/// equivalence, only the ratio to cm (and from cm to inches).
fn mm_to_px(v: f32) -> f32 {
    cm_to_px(v) / 10.0
}

/// Convert `Q` (quarter-millimeter) to px. CSS Values 4 §6.2 conversion
/// table: "1Q = 1/40th of 1cm". Go through [`cm_to_px`] as for [`mm_to_px`].
fn q_to_px(v: f32) -> f32 {
    cm_to_px(v) / 40.0
}

/// Convert `pc` (pica) to px. CSS Values 4 §6.2 conversion table:
/// "1pc = 1/6th of 1in". Go through [`in_to_px`] as for [`mm_to_px`] / [`q_to_px`].
fn pc_to_px(v: f32) -> f32 {
    in_to_px(v) / 6.0
}

/// Convert an already-absolutized [`ComputedLineHeight`] (this element's or
/// the root's) to an **absolute length** usable as an `lh` / `rlh` multiplier.
///
/// # Primary source (§ title + anchor)
///
/// CSS Values 4 §6.1.1 "Font-relative Lengths" [`lh`](https://www.w3.org/TR/css-values-4/#lh)
/// verbatim: "Equal to the computed value of the line-height property of the
/// element on which it is used, converting normal to an absolute length by
/// using only the metrics of the first available font."
///
/// - [`ComputedLineHeight::Length`] — already absolute; return unchanged.
/// - [`ComputedLineHeight::Number`] — its used value is the number multiplied by
///   **this element's** font-size (CSS Inline 3 §5.1
///   <https://www.w3.org/TR/css-inline-3/#propdef-line-height> defines unitless
///   multiplier semantics; line-box height uses exactly this product).
/// - [`ComputedLineHeight::Normal`] — return **`None`**. Resolving `normal` to
///   an absolute length requires "the metrics of the first available font"
///   (real ascent/descent), but `raikiri-style` has no font instance in the
///   style layer. This is the same limit that split out `cap` / `rcap` (see
///   [`crate::property::Length::Lh`]). The spec gives no font-size ratio as a
///   fallback here; do not invent one like those for `ex`/`ch`/`ic`.
///   A caller with a [`NormalLineHeight`] measure passes it to
///   [`used_line_height_length_or`] instead; without one, it selects a
///   fallback for the consuming property (see [`resolve_length_percentage`]
///   and related documentation).
///
/// `normal` is the **initial value** for `line-height`. Returning `None` is
/// therefore common for elements using `lh`/`rlh`, not an edge case.
///
/// ```
/// use raikiri_style::{ComputedLength, ComputedLineHeight, used_line_height_length};
///
/// let font_size = ComputedLength(20.0);
///
/// // Leave `<length>` unchanged.
/// assert_eq!(
///     used_line_height_length(ComputedLineHeight::Length(ComputedLength(30.0)), font_size),
///     Some(ComputedLength(30.0)),
/// );
/// // Multiply `<number>` by this element's font-size.
/// assert_eq!(
///     used_line_height_length(ComputedLineHeight::Number(1.5), font_size),
///     Some(ComputedLength(30.0)),
/// );
/// // Cannot resolve `normal` without font metrics.
/// assert_eq!(
///     used_line_height_length(ComputedLineHeight::Normal, font_size),
///     None,
/// );
/// ```
#[doc(hidden)]
pub fn used_line_height_length(
    line_height: ComputedLineHeight,
    font_size: ComputedLength,
) -> Option<ComputedLength> {
    match line_height {
        ComputedLineHeight::Normal => None,
        ComputedLineHeight::Number(n) => Some(ComputedLength(font_size.0 * n)),
        ComputedLineHeight::Length(l) => Some(l),
    }
}

/// [`used_line_height_length`] with the used length of `normal` supplied by
/// the caller.
///
/// `normal` is the absolute length that `line-height: normal` takes for this
/// element's first available font, as a [`NormalLineHeight`] measured it, or
/// `None` without one; the other values ignore it.
#[doc(hidden)]
pub fn used_line_height_length_or(
    line_height: ComputedLineHeight,
    font_size: ComputedLength,
    normal: Option<ComputedLength>,
) -> Option<ComputedLength> {
    match line_height {
        ComputedLineHeight::Normal => normal,
        _ => used_line_height_length(line_height, font_size),
    }
}

/// Measures font metrics used by cascade length resolution.
///
/// CSS Values 4 §6.1.1 [`lh`](https://www.w3.org/TR/css-values-4/#lh)
/// converts `normal` "to an absolute length by using only the metrics of the
/// first available font". The style layer has no fonts, so a consumer that
/// has them passes an implementation through
/// [`crate::CascadeOptions::normal_line_height`], or the document provides
/// one through [`crate::StyleDom::normal_line_height`]. The same provider may
/// supply the U+0030 advance for `ch`. Without those metrics, `normal` stays
/// unresolved and `ch` uses its specified `0.5em` fallback.
pub trait NormalLineHeight: Send + Sync {
    /// The used `normal` line height in CSS px of the first available font
    /// that `font` selects, or `None` when no font can be measured.
    fn normal_line_height(&self, font: &crate::ChFontKey) -> Option<ComputedLength>;

    /// The U+0030 advance, in CSS px, of the first available font selected by
    /// `font`, or `None` when this provider does not measure `ch`.
    ///
    /// The default keeps existing normal-line-height-only providers source
    /// compatible. A provider may return `Some(0.5em)` when its selected font
    /// has no usable U+0030 glyph; `None` means this provider does not resolve
    /// `ch`. When no provider supplies an advance, cascade uses `0.5em`.
    fn ch_advance(&self, _font: &crate::ChFontKey) -> Option<ComputedLength> {
        None
    }
}

/// A shared [`NormalLineHeight`] for [`crate::CascadeOptions`].
///
/// Two sources compare equal when they share the same measurer.
#[derive(Clone)]
#[non_exhaustive]
pub struct NormalLineHeightSource(pub std::sync::Arc<dyn NormalLineHeight>);

impl NormalLineHeightSource {
    /// Wrap `measurer`.
    pub fn new(measurer: impl NormalLineHeight + 'static) -> Self {
        Self(std::sync::Arc::new(measurer))
    }
}

impl std::fmt::Debug for NormalLineHeightSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NormalLineHeightSource(..)")
    }
}

impl PartialEq for NormalLineHeightSource {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Common helper that multiplies an authored `lh` / `rlh` factor by the basis
/// returned from [`used_line_height_length`]. Pass through `None` when the
/// basis is unresolved (`normal`). Each `resolve_*` function then chooses a
/// fallback (`0px` / `Auto` / `normal`) for its consuming property.
fn resolve_lh_multiplier(v: f32, basis: Option<ComputedLength>) -> Option<ComputedLength> {
    basis.map(|b| ComputedLength(b.0 * v))
}

/// Absolutize specified `font-size` (**phase 2**, using the parent basis).
///
/// `parent_font_size` is the **parent element's** computed font-size. For the
/// parentless root element, pass the initial font-size (16px,
/// [`ComputedLength`]`(16.0)`).
///
/// `self_reference_basis` is the **parent element's** used line-height, used
/// to resolve [`Length::Lh`] (see the `Nlh` row below). The caller first
/// converts it to an absolute length via
/// [`used_line_height_length`]`(parent.line_height, parent.font_size)`.
/// For a parentless root, pass the initial font's measured `normal` line
/// height. Pass `None` if `normal` cannot be resolved.
/// Its name matches the corresponding argument of [`resolve_line_height`]:
/// both are parent bases for self-referential `lh`. The caller's local may
/// still be named `parent_line_height_basis`: caller and callee names need not
/// match, whereas corresponding arguments of sibling functions should.
///
/// # Resolution by unit
///
/// | specified | computed | basis |
/// |---|---|---|
/// | `Npx` | `N` px | identity |
/// | `Npt` / `Ncm` / `Nmm` / `NQ` / `Nin` / `Npc` | per conversion table | CSS Values 4 §6.2 <https://www.w3.org/TR/css-values-4/#absolute-lengths> |
/// | `Nem` / `Nex` / `Nch` | `parent_font_size * N` for `em`; `ex` falls back to `0.5em`; `ch` uses the parent's supplied U+0030 advance or falls back to `0.5em` | parent-metrics clause below + fallback docs for [`Length::Ex`] / [`Length::Ch`] |
/// | `Nic` | `parent_font_size * N` | parent-metrics clause below + fallback docs for [`Length::Ic`] |
/// | `Nrem` / `Nrex` / `Nrch` / `Nric` | `ctx.root_font_size * N` (`rex`/`rch`: also `* 0.5`) | CSS Values 4 §6.1.1 `rem` <https://www.w3.org/TR/css-values-4/#rem> |
/// | `N%` | `parent_font_size * N / 100` | CSS Fonts 4 `font-size` propdef "Percentages: refer to parent element's font size" <https://www.w3.org/TR/css-fonts-4/#propdef-font-size> |
/// | `Nlh` | `self_reference_basis * N`, or [`INITIAL_FONT_SIZE_PX`] if the basis is `None` | "Self-reference for `lh` / `rlh`" below |
/// | `Nrlh` | `ctx.root_line_height * N`, or [`INITIAL_FONT_SIZE_PX`] if the basis is `None` | same |
///
/// Without a [`ResolveContext::ch_advance`], `ch` uses the spec's `0.5em`
/// unknown-metric fallback. When the cascade supplies a font metric, `ch` uses
/// that advance. `ex` / `rex` / `rch` / `ic` / `ric` use their documented
/// fallbacks (see [`Length::Ex`]). `font-size` is a font-* property, so it uses
/// the **parent** basis under the parent-metrics clause, like `em`.
///
/// [`INITIAL_FONT_SIZE_PX`]: crate::computed::INITIAL_FONT_SIZE_PX
///
/// # Self-reference for `lh` / `rlh`
///
/// CSS Values 4 §6.1.1 "Font-relative Lengths"
/// (<https://www.w3.org/TR/css-values-4/#font-relative-lengths>) verbatim:
/// "Similarly, when lh or rlh units are used in the value of the line-height
/// property or font-\* properties on the element they refer to, they resolve
/// against the computed line-height and font metrics of the parent
/// element—or the computed metrics corresponding to the initial values of
/// the font and line-height properties, if the element has no parent."
/// `font-size` is a font-* property, so this clause applies.
///
/// Make the **same distinction** as the "`Length::Lh` — self-reference"
/// and "`Length::Rlh` — a tree-global constant, not self-reference" sections
/// of [`resolve_line_height`]. The quoted clause mentions "lh or rlh" together,
/// so line-height and font-size should resolve them consistently:
///
/// - By definition `lh` refers to "the element on which it is used". On
///   `font-size`, it always refers to itself; fall back to the **parent** basis
///   passed as `self_reference_basis`.
/// - `rlh` refers to "the lh unit on the root element", a tree-global value
///   independent of where it is declared. It is self-referential only when
///   declared on the root. [`crate::specified::SpecifiedValues::finalize_as_root`]
///   handles that case by setting `ctx.root_line_height` to the initial
///   font's measured `normal` line height, or `None`. On a **non-root** element,
///   `font-size: 1rlh` refers to the separately resolved root node and is not
///   self-referential. Like `rlh` on box properties (see [`resolve_length`]),
///   it reads `ctx.root_line_height`, not `self_reference_basis`.
///
/// If the basis is `None` (unresolvable `normal`),
/// fall back to **the `font-size` initial value itself** (`medium` =
/// [`INITIAL_FONT_SIZE_PX`]; CSS Fonts 4 `font-size` propdef: "Initial: medium").
/// This matches [`resolve_line_height`], whose unresolvable `Length::Lh` falls
/// back to its own initial `normal` ([`ComputedLineHeight::Normal`]): treat the
/// invalid declaration as if it had not been made.
/// A **single-property resolver** can return its consuming property's actual
/// initial value. General resolvers such as [`resolve_length`] and
/// [`resolve_length_percentage`] serve **multiple** properties (`border-*-width`,
/// `padding`, etc.) and cannot always do that. Likewise,
/// [`resolve_length_percentage_or_auto`] intercepts the general resolver's 0px
/// fallback to return `Auto`, the actual initial for `width`/`height`.
/// The general resolver's uniform 0px fallback differs from border-width's
/// `medium` = 3px initial value: a **known compromise** (see the "0px fallback
/// for border-width: 1lh — unresolved design compromise" section in the
/// [`resolve_length`] documentation), not a rule for dedicated resolvers.
/// Since `resolve_font_size` only serves `font-size`, it need not inherit this
/// compromise.
///
/// # Primary sources (§ title + anchor)
///
/// - CSS Values 4 §6.1.1 "Font-relative Lengths"
///   (<https://www.w3.org/TR/css-values-4/#font-relative-lengths>): "When used
///   in the value of any font-* property on the element they refer to, the
///   font-relative lengths resolve against the computed metrics of the parent
///   element—or against the computed metrics corresponding to the initial values
///   of the font and line-height properties, if the element has no parent."
///   Therefore `em` in `font-size` uses the **parent** basis, avoiding a
///   reference to its own font-size.
/// - CSS Fonts 4 §2.5 "Font size: the font-size property"
///   (<https://www.w3.org/TR/css-fonts-4/#propdef-font-size>):
///   "Percentages: refer to parent element's font size" /
///   "Computed value: an absolute length".
///
/// # Caller contract
///
/// **Pass [`ResolveContext::initial`] when absolutizing the root element's
/// `font-size`.** The `Rem` / `Rex` / `Rch` / `Ric` arms always read
/// `ctx.root_font_size`. Reusing one `ResolveContext::new(root_font_size)` for
/// the entire tree would make `html { font-size: 2rem }` (likewise `2rex` /
/// `2rch` / `2ric`) self-referential. Under the parent-metrics clause of CSS
/// Values 4 §6.1.1, a parentless root instead uses initial values.
/// **Also pass the initial font's measured `normal` line height (or `None`)
/// for `self_reference_basis`**: the parentless root's basis is the initial
/// `line-height: normal`.
///
/// In the cascade pipeline, [`SpecifiedValues::finalize_as_root`] honors this
/// contract. Three end-to-end checks in [`mod@crate::cascade`] are
/// `rem_on_root_element_resolves_against_initial_font_size`,
/// `rem_below_root_element_resolves_against_root_computed_font_size`, and
/// `rem_on_root_element_box_property_uses_own_font_size`.
/// Direct callers must honor the contract themselves.
///
/// [`SpecifiedValues::finalize_as_root`]: crate::specified::SpecifiedValues::finalize_as_root
///
/// ```
/// use raikiri_style::{ComputedLength, ResolveContext, resolve_font_size};
/// use raikiri_style::property::Length;
///
/// let ctx = ResolveContext::initial();
///
/// // em compounding: 16px → 1.5em → 1.5em = 24px → 36px
/// let child = resolve_font_size(Length::Em(1.5), ComputedLength(16.0), None, &ctx);
/// assert_eq!(child, ComputedLength(24.0));
/// let grandchild = resolve_font_size(Length::Em(1.5), child, None, &ctx);
/// assert_eq!(grandchild, ComputedLength(36.0));
///
/// // `1lh` resolves against the *parent's* used line-height
/// // — not the declaring element's own font-size. Parent: font-size 16px,
/// // `line-height: 1.5` (unitless) → used line-height 24px.
/// let self_reference_basis = Some(ComputedLength(24.0));
/// let font_size =
///     resolve_font_size(Length::Lh(2.0), ComputedLength(16.0), self_reference_basis, &ctx);
/// assert_eq!(font_size, ComputedLength(48.0));
/// ```
#[doc(hidden)]
pub fn resolve_font_size(
    specified: Length,
    parent_font_size: ComputedLength,
    self_reference_basis: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLength {
    match specified {
        Length::Px(v) => ComputedLength(v),
        Length::Pt(v) => ComputedLength(pt_to_px(v)),
        Length::Cm(v) => ComputedLength(cm_to_px(v)),
        Length::Mm(v) => ComputedLength(mm_to_px(v)),
        Length::Q(v) => ComputedLength(q_to_px(v)),
        Length::In(v) => ComputedLength(in_to_px(v)),
        Length::Pc(v) => ComputedLength(pc_to_px(v)),
        Length::Em(v) => ComputedLength(parent_font_size.0 * v),
        Length::Rem(v) => ComputedLength(ctx.root_font_size.0 * v),
        // ex: unknown-metric fallback = 0.5em. `ch` uses the selected
        // parent's U+0030 advance when available, with the same fallback.
        Length::Ex(v) => ComputedLength(parent_font_size.0 * v * 0.5),
        Length::Ch(v) => ComputedLength(
            ctx.ch_advance
                .unwrap_or(ComputedLength(parent_font_size.0 * 0.5))
                .0
                * v,
        ),
        // ic: unknown-metric fallback = 1em (see `Length::Ic`).
        Length::Ic(v) => ComputedLength(parent_font_size.0 * v),
        // rex / rch: use the same fallback against root_font_size (as for `rem`).
        Length::Rex(v) | Length::Rch(v) => ComputedLength(ctx.root_font_size.0 * v * 0.5),
        Length::Ric(v) => ComputedLength(ctx.root_font_size.0 * v),
        // CSS Fonts 4 `font-size` propdef: "Percentages: refer to parent
        // element's font size". This explicitly exempts font-size from the
        // §5.5.1 rule that percentages remain percentages when computed.
        Length::Percent(p) => ComputedLength(parent_font_size.0 * p / 100.0),
        // `lh` / `rlh`: see the self-reference section above. If the basis
        // is `None`, fall back to the initial font-size itself
        // (`INITIAL_FONT_SIZE_PX`), intentionally unlike the generic 0px
        // fallback of `resolve_length` / `resolve_length_percentage`.
        Length::Lh(v) => resolve_lh_multiplier(v, self_reference_basis)
            .unwrap_or(ComputedLength(INITIAL_FONT_SIZE_PX)),
        Length::Rlh(v) => resolve_lh_multiplier(v, ctx.root_line_height)
            .unwrap_or(ComputedLength(INITIAL_FONT_SIZE_PX)),
        Length::Vw(_)
        | Length::Vh(_)
        | Length::Vi(_)
        | Length::Vb(_)
        | Length::Vmin(_)
        | Length::Vmax(_)
        | Length::SizedViewport(..) => {
            ComputedLength(ctx.viewport_length(specified).unwrap_or(0.0))
        }
    }
}

/// Absolutize a mixed-unit `font-size: calc()` against the parent's computed
/// font size, as [`resolve_font_size`] does a plain length: `%`, `em` and
/// the other font-relative terms take the parent's font, and `lh` the
/// parent's line height. The sum is clamped to the `[0,∞]` range (CSS Values
/// 4 "Range Checking", <https://www.w3.org/TR/css-values-4/#calc-range>).
#[doc(hidden)]
pub fn resolve_font_size_calc(
    calc: RelativeCalcLengthPercentage,
    parent_font_size: ComputedLength,
    self_reference_basis: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLength {
    // An `lh` term without a basis, or a sum that overflows, falls back to
    // the initial font size, as a plain unresolvable `lh` does.
    ComputedLength(
        resolve_relative_calc_against_basis(calc, parent_font_size, self_reference_basis, ctx)
            .unwrap_or(INITIAL_FONT_SIZE_PX),
    )
}

/// Absolutize a specified value for a property that accepts only `<length>`
/// (no `<percentage>` in its grammar): **phase 3**, using this node's basis.
///
/// `font_size` is **this element's** computed font-size, resolved in phase 2.
/// Use [`resolve_font_size`] to absolutize `font-size` itself (parent basis).
///
/// # Percentage handling
///
/// The output type [`ComputedLength`] cannot represent percentages, so this
/// helper's `Length::Percent` arm is a zero fallback. A caller that supports
/// percentages must intercept them before calling this helper.
///
/// - `line-height`: [`resolve_line_height`] intercepts percentages and resolves
///   them against the element's font size.
/// - `letter-spacing`: [`resolve_letter_spacing`] retains the percentage in its
///   dedicated computed type and calls this helper only for absolute lengths.
/// - Properties using [`ComputedLengthPercentage`] must use
///   [`resolve_length_percentage`] instead.
///
/// `resolve_length_or_normal` is an older absolute-length helper; it does not
/// preserve percentages and must not be used for a percentage-aware computed
/// value.
///
/// # `Length::Lh` / `Length::Rlh`
///
/// `own_line_height` is the basis of **the element whose property is being
/// resolved**, already absolutized by the caller via
/// [`used_line_height_length`] (as [`resolve_border`] does for `border-*-width`).
/// `rlh` uses the tree-global `ctx.root_line_height`. The self-reference rule
/// in [`Length::Lh`] applies only to `lh`/`rlh` used as `line-height` itself.
/// Even when `resolve_line_height` delegates a `<length>` component here, it
/// has **already intercepted `Length::Lh` / `Length::Rlh`**, so these arms do
/// not encounter that self-reference.
///
/// # 0px fallback for `border-*-width: 1lh`: unresolved design compromise (Finding B)
///
/// When the basis is `None` (`normal` cannot be resolved, as for cap/rcap),
/// fall back to `0px`. **This is different from the `Percent` arm above**,
/// whose input is impossible under the grammar. `Length::Lh` / `Length::Rlh`
/// are valid `border-*-width` inputs. This is an observable fallback, not a
/// mere completeness case for unreachable input.
///
/// CSS Backgrounds 3 §3.3 "Line Thickness: the border-width properties"
/// (<https://www.w3.org/TR/css-backgrounds-3/#border-width>) defines the
/// border-width initial as `medium` (= 3px, handled by
/// [`crate::specified::INITIAL_BORDER`]). Zero is the separate gated result
/// when border-style is `none`/`hidden` (handled by `resolve_border`), not a
/// consequence of whether `lh` can be resolved. Thus
/// `border-top-style: solid; border-top-width: 1lh` with `line-height: normal`
/// unexpectedly produces an **invisible** 0px border. Unlike the `Px(0.0)`
/// fallback for `padding` in `resolve_length_percentage` (its true initial),
/// this value does not match border-width's initial; it is merely a placeholder.
///
/// **`letter-spacing` and `word-spacing` have no such mismatch.** If they
/// reach this fallback via [`resolve_length_or_normal`] (for `1lh` with
/// `line-height: normal`), 0px matches their computed `normal` value ("Computes
/// to zero.", CSS Text 3 §7.2/§7.1). Like padding, these are unlike border-width.
///
/// **`vertical-align: <length>` is also closer to spacing than border-width.**
/// If it reaches this fallback via [`resolve_vertical_align`], 0px matches
/// the spec statement in CSS 2.1 §10.8.1: "The value `0cm` means the same as
/// `baseline`." A zero shift has the same effect as `baseline`.
///
/// We recognize the mismatch but **do not fix it here**. The root cause is
/// the inability to resolve `normal` without real font metrics in the style
/// layer (see [`used_line_height_length`]). A proper fix, perhaps allowing
/// `ComputedLength` to represent "unresolved", is separate future work.
/// A border-specific fallback to `medium` might reuse the style-gating logic
/// already in `resolve_border`; consider it as part of that future work.
/// Here 0px is an explicit independent choice, not a shared path with the
/// `Percent` arm. It avoids inventing a metric ratio, but is **not** claimed
/// to be the correct border-width fallback.
pub(crate) fn resolve_length(
    specified: Length,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLength {
    match specified {
        Length::Px(v) => ComputedLength(v),
        Length::Pt(v) => ComputedLength(pt_to_px(v)),
        Length::Cm(v) => ComputedLength(cm_to_px(v)),
        Length::Mm(v) => ComputedLength(mm_to_px(v)),
        Length::Q(v) => ComputedLength(q_to_px(v)),
        Length::In(v) => ComputedLength(in_to_px(v)),
        Length::Pc(v) => ComputedLength(pc_to_px(v)),
        Length::Em(v) => ComputedLength(font_size.0 * v),
        Length::Rem(v) => ComputedLength(ctx.root_font_size.0 * v),
        // ex uses its unknown-metric fallback. `ch` uses the selected
        // element font's U+0030 advance when available.
        Length::Ex(v) => ComputedLength(font_size.0 * v * 0.5),
        Length::Ch(v) => ComputedLength(
            ctx.ch_advance
                .unwrap_or(ComputedLength(font_size.0 * 0.5))
                .0
                * v,
        ),
        Length::Ic(v) => ComputedLength(font_size.0 * v),
        Length::Rex(v) | Length::Rch(v) => ComputedLength(ctx.root_font_size.0 * v * 0.5),
        Length::Ric(v) => ComputedLength(ctx.root_font_size.0 * v),
        Length::Percent(_) => ComputedLength::ZERO,
        Length::Lh(v) => resolve_lh_multiplier(v, own_line_height).unwrap_or(ComputedLength::ZERO),
        Length::Rlh(v) => {
            resolve_lh_multiplier(v, ctx.root_line_height).unwrap_or(ComputedLength::ZERO)
        }
        Length::Vw(_)
        | Length::Vh(_)
        | Length::Vi(_)
        | Length::Vb(_)
        | Length::Vmin(_)
        | Length::Vmax(_)
        | Length::SizedViewport(..) => {
            ComputedLength(ctx.viewport_length(specified).unwrap_or(0.0))
        }
    }
}

/// Resolve the non-negative length-or-auto `column-width` value.
#[doc(hidden)]
pub fn resolve_column_width(
    specified: crate::property::ColumnWidthValue,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedColumnWidth {
    match specified {
        crate::property::ColumnWidthValue::Auto => ComputedColumnWidth::Auto,
        crate::property::ColumnWidthValue::Length(length) => {
            ComputedColumnWidth::Px(resolve_length(length, font_size, own_line_height, ctx).px())
        }
    }
}

/// Resolve an absolute `word-spacing` length or its `normal` keyword.
///
/// `Normal` becomes [`ComputedLength::ZERO`], as CSS Text 3 §7.1 requires.
/// A `Length` is passed to [`resolve_length`] and the result cannot retain a
/// percentage. `letter-spacing` uses [`resolve_letter_spacing`] instead so its
/// computed percentage and mixed-calc forms remain available.
#[doc(hidden)]
pub fn resolve_length_or_normal(
    specified: LengthOrNormal,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLength {
    match specified {
        // Only the gap properties parse a mixed `calc()`, and they resolve
        // through `resolve_length_percentage_or_normal`.
        LengthOrNormal::Normal | LengthOrNormal::Calc(_) => ComputedLength::ZERO,
        LengthOrNormal::Length(l) => resolve_length(l, font_size, own_line_height, ctx),
    }
}

/// Resolve the computed CSS value for `letter-spacing`.
///
/// Simple percentages and mixed calc percentages remain deferred. Relative
/// lengths, including `em` terms in a mixed calc, resolve against the
/// element's computed font size.
#[doc(hidden)]
pub fn resolve_letter_spacing(
    specified: LetterSpacingValue,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLetterSpacing {
    match specified {
        LetterSpacingValue::Normal => ComputedLetterSpacing::Px(0.0),
        LetterSpacingValue::Length(Length::Percent(percent)) => {
            ComputedLetterSpacing::Percent(percent)
        }
        LetterSpacingValue::Length(length) => {
            ComputedLetterSpacing::Px(resolve_length(length, font_size, own_line_height, ctx).px())
        }
        LetterSpacingValue::Calc(calc) => {
            let ch_advance = ctx
                .ch_advance
                .unwrap_or(ComputedLength(font_size.px() * 0.5));
            let px = calc.px + calc.em * font_size.px() + calc.ch * ch_advance.px();
            if calc.percent == 0.0 {
                ComputedLetterSpacing::Px(px)
            } else if px == 0.0 {
                ComputedLetterSpacing::Percent(calc.percent)
            } else {
                ComputedLetterSpacing::Calc(CalcLengthPercentage {
                    percent: calc.percent,
                    px,
                })
            }
        }
    }
}

/// Resolve `word-spacing` with the CSS Text 4 computed-value rules shared with
/// `letter-spacing`.
#[doc(hidden)]
pub fn resolve_word_spacing(
    specified: WordSpacingValue,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedWordSpacing {
    resolve_letter_spacing(specified, font_size, own_line_height, ctx)
}

/// Absolutize specified `tab-size` (**phase 3**, using this node's basis).
///
/// The spec's computed value is a "number or absolute length". Pass
/// [`TabSize::Number`] through (see [`ComputedTabSize`] and the scope notes in
/// [`crate::property::TabSize`]: resolving actual tab-stop advances needs font
/// metrics and belongs to a downstream consumer). Delegate [`TabSize::Length`]
/// to [`resolve_length`], not [`resolve_length_percentage`], because [`TabSize`]
/// has no percentages. [`resolve_length_or_normal`] makes the same choice of
/// [`resolve_length`] for a length-only grammar. For
/// [`TabSize::Calc`], resolve `px` + `em * font-size` and clamp negative derived
/// values to zero (CSS Values 4 §10.7; see the arm comment).
#[doc(hidden)]
pub fn resolve_tab_size(
    specified: TabSize,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedTabSize {
    match specified {
        TabSize::Number(n) => ComputedTabSize::Number(n),
        TabSize::Length(l) => {
            ComputedTabSize::Length(resolve_length(l, font_size, own_line_height, ctx))
        }
        TabSize::Calc(calc) => {
            // Percentages were rejected when parsed ("Percentages: N/A"), so
            // resolve only `px` + `em`. CSS Values 4 §10.7 requires clamping
            // derived negative lengths to zero for properties that disallow
            // negative lengths. WPT `tab-size-computed.html` checks
            // `"calc(10px - 0.5em)"` (40px font-size → `-10px`) → `"0px"`.
            let px = calc.px + calc.em * font_size.px();
            ComputedTabSize::Length(ComputedLength(px.max(0.0)))
        }
    }
}

/// Absolutize specified `border-spacing` (**phase 3**, using this node's basis).
///
/// CSS Tables 3 §6.1 propdef: "Computed value: two absolute lengths" —
/// Delegate both axes to [`resolve_length`], not percentage-aware
/// [`resolve_length_percentage`], since [`BorderSpacingValue`] has no
/// percentages. [`resolve_tab_size`] uses [`resolve_length`] for the same
/// reason in its `Length` arm.
///
/// # Computed-time clamp
///
/// Clamp negative computed values derived from `calc()` to zero under CSS
/// Values 4 §10.7 (properties that disallow negative lengths cannot compute
/// negative values). WPT `border-spacing-computed.html` checks
/// `"calc(10px - 0.5em)"` (40px font-size → `-10px`) → `"0px"`.
/// A configured raster scale quantizes newly specified gaps to device pixels;
/// an absent scale keeps fractional lengths for vector output. Unchanged
/// components lifted from computed values keep their exact inherited lengths.
/// The parser in [`crate::property`] already rejects authored negative values
/// such as `-20px`; only derived values from calc need clamping here.
///
/// ```
/// use raikiri_style::{ComputedBorderSpacing, ComputedLength, ResolveContext, resolve_border_spacing};
/// use raikiri_style::property::{BorderSpacingValue, Length};
///
/// let ctx = ResolveContext::initial();
/// let font_size = ComputedLength(40.0);
///
/// // Clamp negative derived values to zero (WPT computed-value case).
/// let specified = BorderSpacingValue::new(Length::Em(-0.5), Length::Em(0.5));
/// // NOTE: parsing rejects `-0.5em`, so the pipeline cannot reach this case.
/// // This doctest checks the clamp itself, not a parsed input.
/// let computed = resolve_border_spacing(specified, font_size, None, &ctx);
/// assert_eq!(computed.horizontal, ComputedLength(0.0));
/// assert_eq!(computed.vertical, ComputedLength(20.0));
/// ```
#[doc(hidden)]
pub fn resolve_border_spacing(
    specified: BorderSpacingValue,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedBorderSpacing {
    let resolve = |length, original| {
        let value = ComputedLength(
            resolve_length(length, font_size, own_line_height, ctx)
                .px()
                .max(0.0),
        );
        if matches!(length, Length::Px(px) if Some(px) == original) {
            return value;
        }
        ctx.border_width_device_scale.map_or(value, |scale| {
            snap_border_spacing_to_device_pixels(value, scale)
        })
    };
    ComputedBorderSpacing {
        horizontal: resolve(
            specified.horizontal,
            specified.computed_lengths.map(|v| v[0]),
        ),
        vertical: resolve(specified.vertical, specified.computed_lengths.map(|v| v[1])),
    }
}

/// Quantize raster table gaps without the minimum width required for borders.
fn snap_border_spacing_to_device_pixels(value: ComputedLength, scale: f32) -> ComputedLength {
    if !scale.is_finite() || scale <= 0.0 || !value.px().is_finite() {
        return value;
    }
    let scale = f64::from(scale);
    let device = f64::from(value.px()) * scale;
    // Chromium's integer length conversion allows 0.01 device pixels near an
    // integer. Round that correction in computed-length precision so 4.99f32
    // and 0.99f32 use the same boundary. Keep the multiplication wide.
    let corrected = device + 0.01;
    let pixels = if corrected <= f64::from(f32::MAX) {
        f64::from((corrected as f32).floor())
    } else {
        corrected.floor()
    };
    let result = (pixels / scale) as f32;
    if result.is_finite() {
        ComputedLength(result)
    } else {
        value
    }
}

/// Absolutize specified `vertical-align: baseline | sub | super | middle |
/// text-top | text-bottom | <length> | <percentage>` (**phase 3**, using this
/// node's basis).
///
/// CSS 2.1 §10.8.1 propdef: "Computed value: for `<percentage>` and
/// `<length>` the absolute length, otherwise as specified" — bare keywords are
/// passed through unchanged.
/// Keywords remain keywords when computed; absolutize `<length>` / `<percentage>`.
/// Shared math processing also supplies mixed `calc()` expressions as
/// [`VerticalAlign::Calc`]; this function resolves their percentage term and
/// returns the result as [`VerticalAlign::Length`] with an absolute px value.
///
/// Resolve `<percentage>` against the element's own used line-height
/// (propdef: "Percentages: refer to the 'line-height' of the element itself").
/// The caller has already absolutized `own_line_height` with
/// [`used_line_height_length`]. If `normal` yields `None`, use `0px` (equivalent
/// to `baseline`). As the [`crate::property::VerticalAlign`] documentation notes
/// under "Implemented: `<percentage>`", this is a documented spec deviation,
/// like the `Length::Lh` fallback from `None` to `0px`. Because `0%` itself is
/// equivalent to `baseline` by spec, only nonzero percentages deviate. Access
/// to font metrics should eventually remove this limitation.
///
/// # Why return [`VerticalAlign`] instead of a new `ComputedVerticalAlign` type
///
/// We do **not** split specified and computed types here as with
/// [`FlexBasisValue`]/[`ComputedFlexBasis`]. `raikiri-paint`'s `walk.rs`
/// (`vertical_align_shift_px`) directly takes [`VerticalAlign`] as the type of
/// [`crate::computed::ComputedValues::vertical_align`].
/// Changing the stored [`VerticalAlign`] to a separate computed type
/// would require changing its signature, while integration with raikiri-paint
/// is outside this crate's scope for this property. Instead, absolutize
/// [`Length`] and return it inside the same enum's
/// [`VerticalAlign::Length`] variant. Structurally, [`crate::page`]'s `fb`
/// helper repacks [`ComputedFlexBasis`] into [`FlexBasisValue`], but unlike
/// that helper there is no `Computed* → specified type` conversion: this
/// function uses the same type before and after absolutization.
#[doc(hidden)]
pub fn resolve_vertical_align(
    specified: VerticalAlign,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> VerticalAlign {
    match specified {
        VerticalAlign::Baseline
        | VerticalAlign::Sub
        | VerticalAlign::Super
        | VerticalAlign::Middle
        | VerticalAlign::TextTop
        | VerticalAlign::TextBottom
        | VerticalAlign::Top
        | VerticalAlign::Bottom => specified,
        VerticalAlign::Length(Length::Percent(p)) => {
            let px = own_line_height.map(|b| b.0 * p / 100.0).unwrap_or(0.0);
            VerticalAlign::Length(Length::Px(px))
        }
        VerticalAlign::Length(l) => VerticalAlign::Length(Length::Px(
            resolve_length(l, font_size, own_line_height, ctx).px(),
        )),
        VerticalAlign::Calc(value) => {
            let percent_px = own_line_height
                .map(|line_height| line_height.0 * value.percent / 100.0)
                .unwrap_or(0.0);
            VerticalAlign::Length(Length::Px(value.px + percent_px))
        }
    }
}

/// Resolve `text-decoration-inset` lengths against the declaring element's
/// computed font and line-height.
#[doc(hidden)]
pub fn resolve_text_decoration_inset(
    specified: TextDecorationInset,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedTextDecorationInset {
    match specified {
        TextDecorationInset::Auto => ComputedTextDecorationInset::Auto,
        TextDecorationInset::Lengths { start, end } => ComputedTextDecorationInset::Lengths {
            start: resolve_length(start, font_size, own_line_height, ctx),
            end: resolve_length(end, font_size, own_line_height, ctx),
        },
    }
}

/// Resolve `text-decoration-thickness` at computed-value time.
///
/// Keyword values are retained. Lengths become absolute CSS pixels using the
/// declaring element's font-size and line-height basis.
#[doc(hidden)]
pub fn resolve_text_decoration_thickness(
    specified: TextDecorationThickness,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedTextDecorationThickness {
    match specified {
        TextDecorationThickness::Auto => ComputedTextDecorationThickness::Auto,
        TextDecorationThickness::FromFont => ComputedTextDecorationThickness::FromFont,
        TextDecorationThickness::Length(length) => ComputedTextDecorationThickness::Length(
            resolve_length(length, font_size, own_line_height, ctx),
        ),
    }
}

/// Resolve an inherited `text-underline-offset` length-percentage against
/// the declaring element's font metrics. Percentages are kept relative (CSS
/// Text Decoration 4 §2.8) so they rescale with each inheriting element's font
/// size; deferred mixed `calc()` values still use the conservative `auto`
/// fallback.
#[doc(hidden)]
pub fn resolve_text_underline_offset(
    specified: TextUnderlineOffset,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedTextUnderlineOffset {
    match specified {
        TextUnderlineOffset::Auto => ComputedTextUnderlineOffset::Auto,
        TextUnderlineOffset::Length(Length::Percent(percent)) => {
            ComputedTextUnderlineOffset::Percent(percent)
        }
        TextUnderlineOffset::Length(length) => ComputedTextUnderlineOffset::Length(resolve_length(
            length,
            font_size,
            own_line_height,
            ctx,
        )),
        TextUnderlineOffset::Calc(calc) => {
            match resolve_text_indent_calc_with_context(calc, font_size, ctx) {
                ComputedTextIndent::Px(px) => {
                    ComputedTextUnderlineOffset::Length(ComputedLength(px))
                }
                ComputedTextIndent::Percent(percent) => {
                    ComputedTextUnderlineOffset::Percent(percent)
                }
                ComputedTextIndent::Calc(calc) => ComputedTextUnderlineOffset::Calc(calc),
            }
        }
    }
}

/// Absolutize a specified `<length-percentage>` property (`padding-*`):
/// **phase 3**, using this node's basis.
///
/// Pass `Percent` through **without absolutizing it**: CSS Values 4 §5.5.1
/// (<https://www.w3.org/TR/css-values-4/#combine-percentages>) says "the
/// computed value of a percentage is the specified percentage". Resolution
/// against the containing-block width belongs to the used-value layer (CSS
/// Cascade 5 §4.5 <https://www.w3.org/TR/css-cascade-5/#used>; taffy here).
///
/// # `Length::Lh` / `Length::Rlh`
///
/// `own_line_height` has the same contract as in [`resolve_length`]: the
/// caller already absolutized this element's line-height basis with
/// [`used_line_height_length`]. If it is `None` (`normal` cannot be resolved),
/// fall back to the **`0`** specified initial value for `padding` (CSS Box 3 §4).
/// This is not a fabricated font-metric ratio. It treats a declaration that
/// the style layer cannot resolve as though it were absent. **It is not a
/// formal cascade declaration drop** that falls through to the next candidate:
/// winner selection is complete, and only that winner is replaced by its
/// initial-equivalent value.
#[doc(hidden)]
pub fn resolve_length_percentage(
    specified: Length,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLengthPercentage {
    match specified {
        Length::Px(v) => ComputedLengthPercentage::Px(v),
        Length::Pt(v) => ComputedLengthPercentage::Px(pt_to_px(v)),
        Length::Cm(v) => ComputedLengthPercentage::Px(cm_to_px(v)),
        Length::Mm(v) => ComputedLengthPercentage::Px(mm_to_px(v)),
        Length::Q(v) => ComputedLengthPercentage::Px(q_to_px(v)),
        Length::In(v) => ComputedLengthPercentage::Px(in_to_px(v)),
        Length::Pc(v) => ComputedLengthPercentage::Px(pc_to_px(v)),
        Length::Em(v) => ComputedLengthPercentage::Px(font_size.0 * v),
        Length::Rem(v) => ComputedLengthPercentage::Px(ctx.root_font_size.0 * v),
        // ex and ic use the same fallback ratios as `resolve_length`; ch uses
        // the selected font's advance when the context provides one.
        Length::Ex(v) => ComputedLengthPercentage::Px(font_size.0 * v * 0.5),
        Length::Ch(v) => ComputedLengthPercentage::Px(
            ctx.ch_advance
                .unwrap_or(ComputedLength(font_size.0 * 0.5))
                .0
                * v,
        ),
        Length::Ic(v) => ComputedLengthPercentage::Px(font_size.0 * v),
        Length::Rex(v) | Length::Rch(v) => {
            ComputedLengthPercentage::Px(ctx.root_font_size.0 * v * 0.5)
        }
        Length::Ric(v) => ComputedLengthPercentage::Px(ctx.root_font_size.0 * v),
        Length::Percent(p) => ComputedLengthPercentage::Percent(p),
        Length::Lh(v) => ComputedLengthPercentage::Px(
            resolve_lh_multiplier(v, own_line_height)
                .map(ComputedLength::px)
                .unwrap_or(0.0),
        ),
        Length::Rlh(v) => ComputedLengthPercentage::Px(
            resolve_lh_multiplier(v, ctx.root_line_height)
                .map(ComputedLength::px)
                .unwrap_or(0.0),
        ),
        Length::Vw(_)
        | Length::Vh(_)
        | Length::Vi(_)
        | Length::Vb(_)
        | Length::Vmin(_)
        | Length::Vmax(_)
        | Length::SizedViewport(..) => {
            ComputedLengthPercentage::Px(ctx.viewport_length(specified).unwrap_or(0.0))
        }
    }
}

/// Resolve the deferred `em` coefficient in a `text-indent` calc against the
/// element's computed font size. Percentages remain unresolved for used-value
/// processing. A pure result is collapsed to `Px` or `Percent`; only a mixed
/// result needs the `Calc` computed representation.
#[doc(hidden)]
pub fn resolve_text_indent_calc(
    specified: LengthPercentageCalc,
    font_size: ComputedLength,
) -> ComputedTextIndent {
    resolve_text_indent_calc_with_context(specified, font_size, &ResolveContext::new(font_size))
}

/// Resolve a text-indent-style calc using the context's selected `ch` advance.
pub(crate) fn resolve_text_indent_calc_with_context(
    specified: LengthPercentageCalc,
    font_size: ComputedLength,
    ctx: &ResolveContext,
) -> ComputedTextIndent {
    let ch_advance = ctx.ch_advance.unwrap_or(ComputedLength(font_size.0 * 0.5));
    let px = specified.px + specified.em * font_size.0 + specified.ch * ch_advance.0;
    if specified.percent == 0.0 {
        ComputedTextIndent::Px(px)
    } else if px == 0.0 {
        ComputedTextIndent::Percent(specified.percent)
    } else {
        ComputedTextIndent::Calc(crate::property::CalcLengthPercentage {
            percent: specified.percent,
            px,
        })
    }
}

/// Absolutize specified `<length-percentage> | auto` for **`width` /
/// `height` / `flex-basis`** (**phase 3**, using this node's basis).
/// `margin-*` must use [`resolve_margin_length_or_auto`] instead (Finding A below).
///
/// [`resolve_flex_basis`] makes `flex-basis` the third caller because the spec
/// reuses `<'width'>` (CSS Flexible Box Layout Module Level 1 §7.2.3; see
/// [`crate::property::FlexBasisValue`]). Its grammar literally reuses width's,
/// and its initial is also `auto`. Thus `Auto` is the correct fallback for
/// unresolved `Lh`/`Rlh` on all three properties. This agreement is separate
/// from the reason for excluding margins.
///
/// `Auto` remains a keyword in the computed layer. Handle `Percent` as in
/// [`resolve_length_percentage`]: pass it through for used-value resolution.
///
/// # `Auto` fallback for unresolved `Length::Lh` / `Length::Rlh`
///
/// Do **not** delegate the whole value to [`resolve_length_percentage`]. If the
/// basis (`own_line_height` / `ctx.root_line_height`) is `None` because `normal`
/// cannot be resolved, that function returns `Px(0.0)` (see [`resolve_length_percentage`]). The initial values for
/// `width`/`height` are `auto`, not zero (CSS Sizing 3 §3.1.1
/// <https://www.w3.org/TR/css-sizing-3/#preferred-size-properties>).
/// Intercept `Lh`/`Rlh` and return `Auto` when unresolved. This follows the
/// same policy as [`resolve_length_percentage`]—treat an unresolvable
/// declaration as absent—but uses the correct initial for `width`/`height`.
///
/// # Finding A — `margin-*` does not use this function
///
/// Initially margins also used this resolver. The spec says otherwise: the
/// margin initial (CSS Box 3 §3.1
/// <https://www.w3.org/TR/css-box-3/#margin-physical>, "Initial: 0") is a
/// **definite length of zero**, not `auto`. Unlike width/height, `Px(0.0)` is
/// margin's correct initial. Moreover, `auto` on a margin triggers **real
/// layout behavior**, distributing available space (taffy's auto-margin
/// centering; see `length_percentage_auto_to_taffy` in
/// `raikiri-dom/src/layout.rs`). It is not a neutral "unspecified" value.
/// Applying this function's `Auto` fallback to margins would spuriously
/// activate that layout behavior in the common `line-height: normal` case,
/// such as `<div style="line-height: normal; margin-top: 1lh">`.
#[doc(hidden)]
pub fn resolve_length_percentage_or_auto(
    specified: LengthOrAuto,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLengthPercentageOrAuto {
    match specified {
        LengthOrAuto::Auto => ComputedLengthPercentageOrAuto::Auto,
        LengthOrAuto::MinContent => ComputedLengthPercentageOrAuto::MinContent,
        LengthOrAuto::MaxContent => ComputedLengthPercentageOrAuto::MaxContent,
        LengthOrAuto::FitContent => ComputedLengthPercentageOrAuto::FitContent,
        LengthOrAuto::Stretch => ComputedLengthPercentageOrAuto::Stretch,
        LengthOrAuto::FitContentOf(limit) => ComputedLengthPercentageOrAuto::FitContentOf(
            resolve_non_negative_length_percentage_or_calc(limit, font_size, own_line_height, ctx),
        ),
        LengthOrAuto::Calc(value) => ComputedLengthPercentageOrAuto::Calc(value),
        LengthOrAuto::RelativeCalc(value) => {
            resolve_relative_calc(value, font_size, own_line_height, ctx)
                .map(ComputedLengthPercentageOrAuto::from)
                .unwrap_or(ComputedLengthPercentageOrAuto::Auto)
        }
        LengthOrAuto::Math(value) => {
            match absolutize_length_math(&value, font_size, own_line_height, ctx) {
                Some(value) if !value.has_percentage() => {
                    ComputedLengthPercentageOrAuto::Px(value.resolve(0.0))
                }
                Some(value) => ComputedLengthPercentageOrAuto::Math(value),
                None => ComputedLengthPercentageOrAuto::Auto,
            }
        }
        LengthOrAuto::Length(Length::Lh(v)) => match resolve_lh_multiplier(v, own_line_height) {
            Some(c) => ComputedLengthPercentageOrAuto::Px(c.px()),
            None => ComputedLengthPercentageOrAuto::Auto,
        },
        LengthOrAuto::Length(Length::Rlh(v)) => {
            match resolve_lh_multiplier(v, ctx.root_line_height) {
                Some(c) => ComputedLengthPercentageOrAuto::Px(c.px()),
                None => ComputedLengthPercentageOrAuto::Auto,
            }
        }
        LengthOrAuto::Length(len) => {
            match resolve_length_percentage(len, font_size, own_line_height, ctx) {
                ComputedLengthPercentage::Px(v) => ComputedLengthPercentageOrAuto::Px(v),
                ComputedLengthPercentage::Percent(p) => ComputedLengthPercentageOrAuto::Percent(p),
            }
        }
    }
}

/// [`resolve_length_percentage_or_auto`] for the sizing properties
/// (`width`, `height`, their `min-` / `max-` forms and logical aliases),
/// whose range is `[0, ∞]`.
///
/// CSS Values 4 "Range Checking"
/// (<https://www.w3.org/TR/css-values-4/#calc-range>) clamps a math function
/// that resolves outside the property's range rather than invalidating it, so
/// a mixed `calc()` such as `calc(1em - 20px)` that computes to a negative
/// length becomes zero. Insets accept negative lengths and keep using
/// [`resolve_length_percentage_or_auto`].
#[doc(hidden)]
pub fn resolve_size_length_percentage_or_auto(
    specified: LengthOrAuto,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLengthPercentageOrAuto {
    let mathematical = matches!(
        &specified,
        LengthOrAuto::RelativeCalc(_) | LengthOrAuto::Math(_)
    );
    let computed = resolve_length_percentage_or_auto(specified, font_size, own_line_height, ctx);
    match computed {
        ComputedLengthPercentageOrAuto::Px(px) if mathematical => {
            ComputedLengthPercentageOrAuto::Px(px.max(0.0))
        }
        // A calc without a percentage term is fully known now.
        ComputedLengthPercentageOrAuto::Calc(calc) if calc.percent == 0.0 && calc.px < 0.0 => {
            ComputedLengthPercentageOrAuto::Px(0.0)
        }
        other => other,
    }
}

/// Absolutize the font-relative and viewport terms of a mixed `calc()`
/// (CSS Values 4 "Computed Value",
/// <https://www.w3.org/TR/css-values-4/#calc-computed-value>),
/// keeping the percentage for used-value resolution. A result without a
/// percentage collapses to `Px`, one without a length offset to `Percent`.
///
/// Returns `None` when an `lh` / `rlh` term has no basis because
/// `line-height: normal` cannot be resolved; callers apply their own
/// fallback, as for a plain `lh` length.
fn resolve_relative_calc(
    value: RelativeCalcLengthPercentage,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> Option<ComputedLengthPercentageOrCalc> {
    resolve_relative_calc_with(
        value,
        font_size,
        own_line_height,
        ctx,
        |coefficient, basis| resolve_lh_multiplier(coefficient, basis).map(ComputedLength::px),
    )
}

/// Resolve a relative `calc()` whose percentage refers to `basis` (also the
/// `em` basis) down to one length clamped to `[0,∞]`, for properties that
/// accept no negative values and compute to an absolute length.
///
/// `None` when an `lh` term has no basis, or when the sum is not finite
/// (an overflowing percentage term included).
fn resolve_relative_calc_against_basis(
    calc: RelativeCalcLengthPercentage,
    basis: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> Option<f32> {
    let px = match resolve_relative_calc(calc, basis, own_line_height, ctx)? {
        ComputedLengthPercentageOrCalc::Px(px) => px,
        ComputedLengthPercentageOrCalc::Percent(percent) => basis.0 * (percent / 100.0),
        ComputedLengthPercentageOrCalc::Calc(calc) => calc.px + basis.0 * (calc.percent / 100.0),
    };
    px.is_finite().then_some(px.max(0.0))
}

/// [`resolve_relative_calc`] with `lh_term` resolving each `lh` / `rlh`
/// coefficient against its basis; `None` from it makes the whole result
/// `None`.
fn resolve_relative_calc_with(
    value: RelativeCalcLengthPercentage,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
    lh_term: impl Fn(f32, Option<ComputedLength>) -> Option<f32>,
) -> Option<ComputedLengthPercentageOrCalc> {
    let px = relative_calc_length_px(value, font_size, own_line_height, ctx, lh_term)?;
    Some(if value.percent == 0.0 {
        ComputedLengthPercentageOrCalc::Px(px)
    } else if px == 0.0 {
        ComputedLengthPercentageOrCalc::Percent(value.percent)
    } else {
        ComputedLengthPercentageOrCalc::Calc(CalcLengthPercentage {
            percent: value.percent,
            px,
        })
    })
}

/// The length terms of a relative `calc()` summed in CSS px, or `None` when
/// `lh_term` gives `None` or the sum is not finite.
pub(crate) fn relative_calc_length_px(
    value: RelativeCalcLengthPercentage,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
    lh_term: impl Fn(f32, Option<ComputedLength>) -> Option<f32>,
) -> Option<f32> {
    let viewport = |length: Length| ctx.viewport_length(length).unwrap_or(0.0);
    let mut px = value.px;
    for (unit, coefficient) in value.relative_terms() {
        px += match unit {
            RelativeCalcUnit::Em => coefficient * font_size.0,
            // Without a supplied `ch_advance`, use the `0.5em` fallback for
            // a plain `ch` length. Cascade resolves it with the selected
            // font's advance when a metric provider is available.
            RelativeCalcUnit::Ch => {
                coefficient
                    * ctx
                        .ch_advance
                        .unwrap_or(ComputedLength(font_size.0 * 0.5))
                        .0
            }
            RelativeCalcUnit::Rem => coefficient * ctx.root_font_size.0,
            RelativeCalcUnit::Lh => lh_term(coefficient, own_line_height)?,
            RelativeCalcUnit::Rlh => lh_term(coefficient, ctx.root_line_height)?,
            RelativeCalcUnit::Vw => viewport(Length::Vw(coefficient)),
            RelativeCalcUnit::Vh => viewport(Length::Vh(coefficient)),
            RelativeCalcUnit::Vi => viewport(Length::Vi(coefficient)),
            RelativeCalcUnit::Vb => viewport(Length::Vb(coefficient)),
            RelativeCalcUnit::Vmin => viewport(Length::Vmin(coefficient)),
            RelativeCalcUnit::Vmax => viewport(Length::Vmax(coefficient)),
        };
    }
    px.is_finite().then_some(px)
}

/// Absolutize a one-axis `<position>` offset (**phase 3**, using this node's
/// basis). Retain the `Start`/`End` edge and delegate only its
/// `<length-percentage>` payload to [`resolve_length_percentage`] (see the
/// reason for retaining edges in [`ComputedCssPositionOffset`]).
pub(crate) fn resolve_css_position_offset(
    specified: CssPositionOffset,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedCssPositionOffset {
    match specified {
        CssPositionOffset::Start(l) => ComputedCssPositionOffset::Start(resolve_length_percentage(
            l,
            font_size,
            own_line_height,
            ctx,
        )),
        CssPositionOffset::End(l) => ComputedCssPositionOffset::End(resolve_length_percentage(
            l,
            font_size,
            own_line_height,
            ctx,
        )),
        CssPositionOffset::Calc(calc) => ComputedCssPositionOffset::Calc(calc),
        CssPositionOffset::Compared(compared) => ComputedCssPositionOffset::Compared(compared),
        // An `lh` term without a basis falls back to zero, as for a plain
        // `lh` offset. Only that term is dropped: an end-edge offset was
        // folded to `100% - offset` at parse time, and its percentage keeps
        // it on the end edge.
        CssPositionOffset::RelativeCalc(calc) => match resolve_relative_calc_with(
            calc,
            font_size,
            own_line_height,
            ctx,
            |coefficient, basis| {
                Some(resolve_lh_multiplier(coefficient, basis).map_or(0.0, ComputedLength::px))
            },
        )
        .unwrap_or(ComputedLengthPercentageOrCalc::Px(0.0))
        {
            ComputedLengthPercentageOrCalc::Px(px) => {
                ComputedCssPositionOffset::Start(ComputedLengthPercentage::Px(px))
            }
            ComputedLengthPercentageOrCalc::Percent(percent) => {
                ComputedCssPositionOffset::Start(ComputedLengthPercentage::Percent(percent))
            }
            ComputedLengthPercentageOrCalc::Calc(calc) => ComputedCssPositionOffset::Calc(calc),
        },
    }
}

/// Absolutize a specified `<position>` (for `background-position`, etc.)
/// in **phase 3**, using this node's basis. Delegate each axis to
/// [`resolve_css_position_offset`].
///
/// Since [`CssPosition`] is `#[non_exhaustive]`, no external doctest can
/// construct it with a struct literal (as for [`resolve_border_radius`],
/// [`resolve_box_shadow_item`], and [`resolve_outline`]). Instead, the module's
/// unit tests include `resolve_css_position_absolutizes_each_offset`.
#[doc(hidden)]
pub fn resolve_css_position(
    specified: CssPosition,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedCssPosition {
    ComputedCssPosition {
        horizontal: resolve_css_position_offset(
            specified.horizontal,
            font_size,
            own_line_height,
            ctx,
        ),
        vertical: resolve_css_position_offset(specified.vertical, font_size, own_line_height, ctx),
    }
}

/// Absolutize specified `background-size: <bg-size>` (**phase 3**, using
/// this node's basis). Pass `cover`/`contain` through as keywords. Delegate
/// each `Explicit` axis to [`resolve_length_percentage_or_auto`]. It has the
/// same shape as `width`/`height`: an unresolved `Lh`/`Rlh` becomes `Auto`.
/// This is correct because [`BackgroundSize`] also has `auto` as its initial.
///
/// ```
/// use raikiri_style::{ComputedLength, ResolveContext, resolve_background_size};
/// use raikiri_style::property::{BackgroundSize, Length, LengthOrAuto};
///
/// let ctx = ResolveContext::initial();
/// let font_size = ComputedLength(16.0);
///
/// let specified = BackgroundSize::Explicit {
///     width: LengthOrAuto::Length(Length::Em(2.0)),
///     height: LengthOrAuto::Auto,
/// };
/// let computed = resolve_background_size(specified, font_size, None, &ctx);
/// assert_eq!(
///     computed,
///     raikiri_style::ComputedBackgroundSize::Explicit {
///         width: raikiri_style::ComputedLengthPercentageOrAuto::Px(32.0),
///         height: raikiri_style::ComputedLengthPercentageOrAuto::Auto,
///     },
/// );
/// ```
#[doc(hidden)]
pub fn resolve_background_size(
    specified: BackgroundSize,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedBackgroundSize {
    match specified {
        BackgroundSize::Cover => ComputedBackgroundSize::Cover,
        BackgroundSize::Contain => ComputedBackgroundSize::Contain,
        BackgroundSize::Explicit { width, height } => {
            // Each axis is `<length-percentage [0,∞]>`, so a `calc()` is
            // clamped like a sizing property. A font-relative calc() whose
            // length terms cancel leaves a bare percentage, clamped as well.
            let axis = |value| match resolve_size_length_percentage_or_auto(
                value,
                font_size,
                own_line_height,
                ctx,
            ) {
                ComputedLengthPercentageOrAuto::Percent(percent) => {
                    ComputedLengthPercentageOrAuto::Percent(percent.max(0.0))
                }
                computed => computed,
            };
            ComputedBackgroundSize::Explicit {
                width: axis(width),
                height: axis(height),
            }
        }
    }
}

/// Absolutize a `<gradient>` payload in `background-image` / `mask-image`
/// (**phase 3**, using this node's basis).
///
/// Pass `None` / `Url(String)` through: they already have computed form.
/// For a `Gradient(..)`, absolutize only font-relative parts of its
/// `<length-percentage>` payloads (`GradientColorStop::position` and `hint`,
/// `RadialSize::Circle`/`Ellipse`, and `CssPosition` in
/// `RadialGradient`/`ConicGradient`) using font-size, root-font-size, and
/// `own_line_height`. Retain `<percentage>` in the computed layer (CSS Values
/// 4 §5.5.1). Its basis, the gradient-box dimensions, belongs to paint and
/// used-value resolution outside this crate. Rather than special-case
/// `Percent`, rely on [`resolve_length_percentage`] to pass it through, as for
/// `padding`/`margin`/`background-position`.
#[doc(hidden)]
pub fn resolve_background_image(
    specified: BackgroundImage,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> BackgroundImage {
    match specified {
        BackgroundImage::None | BackgroundImage::Url(_) | BackgroundImage::DensityUrl { .. } => {
            specified
        }
        BackgroundImage::Gradient(g) => BackgroundImage::Gradient(Arc::new(resolve_gradient(
            Arc::unwrap_or_clone(g),
            font_size,
            own_line_height,
            ctx,
        ))),
    }
}

/// Absolutize a `<gradient>`'s `<length-percentage>` payloads (CSS Images 4
/// §3) in **phase 3**, using this node's basis. Pass through `Percent` as
/// documented by [`resolve_background_image`].
#[doc(hidden)]
pub fn resolve_gradient(
    specified: Gradient,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> Gradient {
    match specified {
        Gradient::Linear(g) => {
            Gradient::Linear(resolve_linear_gradient(g, font_size, own_line_height, ctx))
        }
        Gradient::Radial(g) => {
            Gradient::Radial(resolve_radial_gradient(g, font_size, own_line_height, ctx))
        }
        Gradient::Conic(g) => {
            Gradient::Conic(resolve_conic_gradient(g, font_size, own_line_height, ctx))
        }
    }
}

fn absolutized_css_position(
    specified: CssPosition,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> CssPosition {
    lift_css_position(resolve_css_position(
        specified,
        font_size,
        own_line_height,
        ctx,
    ))
}

fn resolve_gradient_color_stops(
    stops: &Arc<Vec<GradientColorStop>>,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> Arc<Vec<GradientColorStop>> {
    let absolutize = |l| {
        lift_length_percentage_or_calc(resolve_length_percentage_or_calc(
            l,
            font_size,
            own_line_height,
            ctx,
        ))
    };
    Arc::new(
        stops
            .iter()
            .map(|stop| GradientColorStop {
                color: stop.color,
                position: stop.position.map(absolutize),
                hint: stop.hint.map(absolutize),
            })
            .collect(),
    )
}

fn resolve_radial_size(
    specified: RadialSize,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> RadialSize {
    let radius = |l| {
        lift_length_percentage_or_calc(resolve_non_negative_length_percentage_or_calc(
            l,
            font_size,
            own_line_height,
            ctx,
        ))
    };
    match specified {
        RadialSize::Extent(e) => RadialSize::Extent(e),
        RadialSize::Circle(l) => RadialSize::Circle(radius(l)),
        RadialSize::Ellipse(a, b) => RadialSize::Ellipse(radius(a), radius(b)),
    }
}

/// The interpolation of a gradient resolved against an element whose `color`
/// has the syntax `ctx` tells. A gradient that left its default space to the
/// `currentcolor` stops takes Oklab if the color is written in a modern
/// syntax, and keeps sRGB if not (see
/// [`GradientColorInterpolation::follows_current_color`]).
fn settled_interpolation(
    specified: GradientColorInterpolation,
    ctx: &ResolveContext,
) -> GradientColorInterpolation {
    if !specified.follows_current_color {
        return specified;
    }
    GradientColorInterpolation {
        color_space: if ctx.current_color_modern {
            MixColorSpace::Oklab
        } else {
            specified.color_space
        },
        follows_current_color: false,
        ..specified
    }
}

fn resolve_linear_gradient(
    specified: LinearGradient,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> LinearGradient {
    LinearGradient {
        repeating: specified.repeating,
        direction: specified.direction,
        interpolation: settled_interpolation(specified.interpolation, ctx),
        stops: resolve_gradient_color_stops(&specified.stops, font_size, own_line_height, ctx),
    }
}

fn resolve_radial_gradient(
    specified: RadialGradient,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> RadialGradient {
    RadialGradient {
        repeating: specified.repeating,
        shape: specified.shape,
        size: resolve_radial_size(specified.size, font_size, own_line_height, ctx),
        position: absolutized_css_position(specified.position, font_size, own_line_height, ctx),
        interpolation: settled_interpolation(specified.interpolation, ctx),
        stops: resolve_gradient_color_stops(&specified.stops, font_size, own_line_height, ctx),
    }
}

fn resolve_conic_gradient(
    specified: ConicGradient,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ConicGradient {
    ConicGradient {
        repeating: specified.repeating,
        angle: specified.angle,
        position: absolutized_css_position(specified.position, font_size, own_line_height, ctx),
        interpolation: settled_interpolation(specified.interpolation, ctx),
        stops: Arc::new(
            specified
                .stops
                .iter()
                .cloned()
                .collect::<Vec<AngularColorStop>>(),
        ),
    }
}

/// Absolutize specified `flex-basis: content | <'width'>` (**phase 3**,
/// using this node's basis).
///
/// Pass `content` through as a keyword (see [`ComputedFlexBasis::Content`] and
/// the scope notes in [`crate::property::FlexBasisValue`]). Resolve the affine
/// length forms with the shared leaf and relative-calc helpers. Apply the same
/// unresolved `Lh`/`Rlh` fallback and nonnegative math range policy as
/// [`resolve_size_length_percentage_or_auto`]. Comparison trees remain outside
/// the current flex-basis grammar.
#[doc(hidden)]
pub fn resolve_flex_basis(
    specified: FlexBasisValue,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedFlexBasis {
    match specified {
        FlexBasisValue::Content => ComputedFlexBasis::Content,
        FlexBasisValue::MinContent => ComputedFlexBasis::MinContent,
        FlexBasisValue::MaxContent => ComputedFlexBasis::MaxContent,
        FlexBasisValue::FitContent => ComputedFlexBasis::FitContent,
        FlexBasisValue::Stretch => ComputedFlexBasis::Stretch,
        FlexBasisValue::Auto => ComputedFlexBasis::Auto,
        FlexBasisValue::Length(Length::Lh(_)) if own_line_height.is_none() => {
            ComputedFlexBasis::Auto
        }
        FlexBasisValue::Length(Length::Rlh(_)) if ctx.root_line_height.is_none() => {
            ComputedFlexBasis::Auto
        }
        FlexBasisValue::Length(len) => {
            match resolve_length_percentage(len, font_size, own_line_height, ctx) {
                ComputedLengthPercentage::Px(px) => ComputedFlexBasis::Px(px.max(0.0)),
                ComputedLengthPercentage::Percent(percent) => {
                    ComputedFlexBasis::Percent(percent.max(0.0))
                }
            }
        }
        FlexBasisValue::Calc(calc) if calc.percent == 0.0 && calc.px < 0.0 => {
            ComputedFlexBasis::Px(0.0)
        }
        FlexBasisValue::Calc(calc) => ComputedFlexBasis::Calc(calc),
        FlexBasisValue::RelativeCalc(calc) => {
            match resolve_relative_calc(calc, font_size, own_line_height, ctx) {
                Some(ComputedLengthPercentageOrCalc::Px(px)) => ComputedFlexBasis::Px(px.max(0.0)),
                Some(ComputedLengthPercentageOrCalc::Percent(percent)) => {
                    ComputedFlexBasis::Percent(percent.max(0.0))
                }
                Some(ComputedLengthPercentageOrCalc::Calc(calc)) => ComputedFlexBasis::Calc(calc),
                None => ComputedFlexBasis::Auto,
            }
        }
    }
}

/// Absolutize specified `<track-breadth>` (**phase 3**, using this node's
/// basis). Pass through keywords and `<flex>`; only `<length-percentage>` changes.
#[doc(hidden)]
pub fn resolve_grid_track_breadth(
    specified: GridTrackBreadth,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedGridTrackBreadth {
    match specified {
        GridTrackBreadth::Auto => ComputedGridTrackBreadth::Auto,
        GridTrackBreadth::MinContent => ComputedGridTrackBreadth::MinContent,
        GridTrackBreadth::MaxContent => ComputedGridTrackBreadth::MaxContent,
        GridTrackBreadth::Flex(f) => ComputedGridTrackBreadth::Flex(f),
        GridTrackBreadth::Calc(calc) => {
            resolve_grid_breadth_calc(calc, font_size, own_line_height, ctx)
        }
        GridTrackBreadth::Length(len) => {
            match resolve_length_percentage(len, font_size, own_line_height, ctx) {
                ComputedLengthPercentage::Px(v) => ComputedGridTrackBreadth::Px(v),
                ComputedLengthPercentage::Percent(p) => ComputedGridTrackBreadth::Percent(p),
            }
        }
    }
}

/// Absolutize the mixed `calc()` arm of a `<track-breadth>` or
/// `<inflexible-breadth>`; a negative result is clamped as for the other
/// `<length-percentage [0,∞]>` values.
fn resolve_grid_breadth_calc(
    calc: LengthPercentageOrCalc,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedGridTrackBreadth {
    match resolve_non_negative_length_percentage_or_calc(calc, font_size, own_line_height, ctx) {
        ComputedLengthPercentageOrCalc::Px(v) => ComputedGridTrackBreadth::Px(v),
        ComputedLengthPercentageOrCalc::Percent(p) => ComputedGridTrackBreadth::Percent(p),
        ComputedLengthPercentageOrCalc::Calc(c) => ComputedGridTrackBreadth::Calc(c),
    }
}

/// Absolutize specified `<inflexible-breadth>` (**phase 3**, using this node's
/// basis). As explained by [`ComputedGridTrackBreadth`], the result type matches
/// [`resolve_grid_track_breadth`]. Since
/// [`crate::property::GridInflexibleBreadth`] has no `<flex>` variant, this
/// function cannot structurally return [`ComputedGridTrackBreadth::Flex`].
#[doc(hidden)]
pub fn resolve_grid_inflexible_breadth(
    specified: GridInflexibleBreadth,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedGridTrackBreadth {
    match specified {
        GridInflexibleBreadth::Auto => ComputedGridTrackBreadth::Auto,
        GridInflexibleBreadth::MinContent => ComputedGridTrackBreadth::MinContent,
        GridInflexibleBreadth::MaxContent => ComputedGridTrackBreadth::MaxContent,
        GridInflexibleBreadth::Calc(calc) => {
            resolve_grid_breadth_calc(calc, font_size, own_line_height, ctx)
        }
        GridInflexibleBreadth::Length(len) => {
            match resolve_length_percentage(len, font_size, own_line_height, ctx) {
                ComputedLengthPercentage::Px(v) => ComputedGridTrackBreadth::Px(v),
                ComputedLengthPercentage::Percent(p) => ComputedGridTrackBreadth::Percent(p),
            }
        }
    }
}

/// Absolutize specified `<track-size>` (**phase 3**, using this node's basis).
#[doc(hidden)]
pub fn resolve_grid_track_size(
    specified: GridTrackSize,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedGridTrackSize {
    match specified {
        GridTrackSize::Breadth(b) => ComputedGridTrackSize::Breadth(resolve_grid_track_breadth(
            b,
            font_size,
            own_line_height,
            ctx,
        )),
        GridTrackSize::MinMax(min, max) => ComputedGridTrackSize::MinMax(
            resolve_grid_inflexible_breadth(min, font_size, own_line_height, ctx),
            resolve_grid_track_breadth(max, font_size, own_line_height, ctx),
        ),
        GridTrackSize::FitContent(len) => ComputedGridTrackSize::FitContent(
            resolve_length_percentage(len, font_size, own_line_height, ctx),
        ),
    }
}

/// Absolutize specified [`crate::property::GridTrackList`] (**phase 3**,
/// using this node's basis). Clone and carry `line_names` unchanged: they
/// contain no lengths.
#[doc(hidden)]
pub fn resolve_grid_track_list(
    specified: &GridTrackList,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedGridTrackList {
    ComputedGridTrackList {
        line_names: specified.line_names.clone(),
        components: specified
            .components
            .iter()
            .cloned()
            .map(|c| match c {
                GridTrackListComponent::Size(s) => ComputedGridTrackListComponent::Size(
                    resolve_grid_track_size(s, font_size, own_line_height, ctx),
                ),
                GridTrackListComponent::Repeat(GridTrackRepeat {
                    count,
                    line_names,
                    tracks,
                }) => ComputedGridTrackListComponent::Repeat(ComputedGridTrackRepeat {
                    count,
                    line_names,
                    tracks: tracks
                        .into_iter()
                        .map(|t| resolve_grid_track_size(t, font_size, own_line_height, ctx))
                        .collect(),
                }),
            })
            .collect(),
    }
}

/// Absolutize specified `grid-template-columns` / `grid-template-rows`
/// values of `none | <track-list> | <auto-track-list>` (**phase 3**,
/// using this node's basis).
/// Pass through `none` as a keyword.
#[doc(hidden)]
pub fn resolve_grid_template_tracks(
    specified: GridTemplateTracks,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedGridTemplateTracks {
    match specified {
        GridTemplateTracks::None => ComputedGridTemplateTracks::None,
        GridTemplateTracks::List(list) => ComputedGridTemplateTracks::List(Arc::new(
            resolve_grid_track_list(&list, font_size, own_line_height, ctx),
        )),
    }
}

/// Absolutize `grid-auto-columns` / `grid-auto-rows` specified `<track-size>+`
/// values (**phase 3**, using this node's basis).
#[doc(hidden)]
pub fn resolve_grid_auto_track_list(
    specified: &[GridTrackSize],
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> Arc<Vec<ComputedGridTrackSize>> {
    Arc::new(
        specified
            .iter()
            .cloned()
            .map(|t| resolve_grid_track_size(t, font_size, own_line_height, ctx))
            .collect(),
    )
}

/// Absolutize a specified `contain-intrinsic-width` / `-height` (**phase 3**,
/// using this node's basis): the length becomes absolute, the keywords stay.
pub(crate) fn resolve_contain_intrinsic_size(
    specified: ContainIntrinsicSize,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedContainIntrinsicSize {
    ComputedContainIntrinsicSize {
        auto: specified.auto,
        length: specified.length.map(|length| match length {
            ContainIntrinsicLength::Length(length) => {
                resolve_length(length, font_size, own_line_height, ctx)
            }
            // A sum is clamped to `[0,∞]`; the percentage term was rejected
            // when parsed, and an `lh` term without a basis, like a sum that
            // overflows, falls back to zero as the other length properties do.
            ContainIntrinsicLength::Calc(calc) => ComputedLength(
                resolve_relative_calc_against_basis(calc, font_size, own_line_height, ctx)
                    .unwrap_or(0.0),
            ),
        }),
    }
}

/// Absolutize specified `row-gap` / `column-gap` values of
/// `normal | <length-percentage [0,∞]>` (**phase 3**, using this node's basis).
///
/// `normal` stays a keyword when computed (see
/// [`ComputedLengthPercentageOrNormal`]). This deliberately differs from the
/// `normal → ComputedLength::ZERO` behavior for `letter-spacing`/`word-spacing`
/// in [`resolve_length_or_normal`], because the specs use different wording.
/// Delegate `<length-percentage>` to [`resolve_length_percentage`]; percentages
/// pass through for downstream used-value resolution (taffy).
#[doc(hidden)]
pub fn resolve_length_percentage_or_normal(
    specified: LengthOrNormal,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLengthPercentageOrNormal {
    match specified {
        LengthOrNormal::Normal => ComputedLengthPercentageOrNormal::Normal,
        LengthOrNormal::Length(len) => {
            match resolve_length_percentage(len, font_size, own_line_height, ctx) {
                ComputedLengthPercentage::Px(v) => ComputedLengthPercentageOrNormal::Px(v),
                ComputedLengthPercentage::Percent(p) => {
                    ComputedLengthPercentageOrNormal::Percent(p)
                }
            }
        }
        LengthOrNormal::Calc(calc) => {
            match resolve_non_negative_length_percentage_or_calc(
                calc,
                font_size,
                own_line_height,
                ctx,
            ) {
                ComputedLengthPercentageOrCalc::Px(v) => ComputedLengthPercentageOrNormal::Px(v),
                ComputedLengthPercentageOrCalc::Percent(p) => {
                    ComputedLengthPercentageOrNormal::Percent(p)
                }
                ComputedLengthPercentageOrCalc::Calc(c) => {
                    ComputedLengthPercentageOrNormal::Calc(c)
                }
            }
        }
    }
}

/// Absolutize a `<length-percentage [0,∞]>` that may be a mixed `calc()`
/// (`padding-*`, the length sides of `border-image-width`).
///
/// A plain length or percentage resolves as in [`resolve_length_percentage`].
/// A `calc()` keeps its percentage for used-value time; one without a
/// percentage is clamped to zero now (CSS Values 4 "Range Checking",
/// <https://www.w3.org/TR/css-values-4/#calc-range>), and one with a
/// percentage is clamped by its consumer once the basis is known.
#[doc(hidden)]
pub fn resolve_non_negative_length_percentage_or_calc(
    specified: LengthPercentageOrCalc,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLengthPercentageOrCalc {
    match resolve_length_percentage_or_calc(specified, font_size, own_line_height, ctx) {
        ComputedLengthPercentageOrCalc::Px(px) => ComputedLengthPercentageOrCalc::Px(px.max(0.0)),
        ComputedLengthPercentageOrCalc::Percent(percent) => {
            ComputedLengthPercentageOrCalc::Percent(percent.max(0.0))
        }
        calc @ ComputedLengthPercentageOrCalc::Calc(_) => calc,
    }
}

/// Absolutize the length leaves of a comparison function, keeping its
/// percentages for used-value time. `None` when a leaf has no basis (`lh`
/// without a line height) or does not stay finite.
fn absolutize_length_math(
    value: &crate::property::LengthMath,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> Option<std::sync::Arc<crate::property::ComputedLengthMath>> {
    value.absolutize(|length| {
        if matches!(length, Length::Lh(_)) && own_line_height.is_none()
            || matches!(length, Length::Rlh(_)) && ctx.root_line_height.is_none()
        {
            return None;
        }
        let value = match resolve_length_percentage(length, font_size, own_line_height, ctx) {
            ComputedLengthPercentage::Px(px) => CalcLengthPercentage { px, percent: 0.0 },
            ComputedLengthPercentage::Percent(percent) => CalcLengthPercentage { px: 0.0, percent },
        };
        (value.px.is_finite() && value.percent.is_finite()).then_some(value)
    })
}

/// Absolutize a specified `padding-*` side.
///
/// A linear value resolves as in
/// [`resolve_non_negative_length_percentage_or_calc`]. A comparison function
/// without a percentage folds to its non-negative length now; one with a
/// percentage keeps its branches, and its consumer clamps the result once the
/// basis is known (CSS Values 4 "Range Checking",
/// <https://www.w3.org/TR/css-values-4/#calc-range>). A leaf without a basis
/// falls back to the initial `0`.
#[doc(hidden)]
pub fn resolve_padding(
    specified: &crate::property::PaddingValue,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedPadding {
    match specified {
        crate::property::PaddingValue::Linear(value) => ComputedPadding::Linear(
            resolve_non_negative_length_percentage_or_calc(*value, font_size, own_line_height, ctx),
        ),
        crate::property::PaddingValue::Math(value) => {
            match absolutize_length_math(value, font_size, own_line_height, ctx) {
                Some(value) if value.has_percentage() => ComputedPadding::Math(value),
                Some(value) => ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Px(
                    value.resolve(0.0).max(0.0),
                )),
                None => ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Px(0.0)),
            }
        }
    }
}

/// Absolutize a `<length-percentage>` that may be a mixed `calc()` and has no
/// range restriction, such as a `translate()` argument.
///
/// A plain length or percentage resolves as in [`resolve_length_percentage`].
/// A `calc()` keeps its percentage for used-value time, and one whose
/// percentage is zero folds to a length.
#[doc(hidden)]
pub fn resolve_length_percentage_or_calc(
    specified: LengthPercentageOrCalc,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLengthPercentageOrCalc {
    let resolved = match specified {
        LengthPercentageOrCalc::Length(length) => {
            return resolve_length_percentage(length, font_size, own_line_height, ctx).into();
        }
        LengthPercentageOrCalc::Calc(calc) => ComputedLengthPercentageOrCalc::Calc(calc),
        // An `lh` term without a basis falls back to zero, as a plain `lh`
        // does; the other terms keep their values. A sum that overflows
        // falls back to zero, the initial value of the properties that use
        // this resolver.
        LengthPercentageOrCalc::RelativeCalc(calc) => resolve_relative_calc_with(
            calc,
            font_size,
            own_line_height,
            ctx,
            |coefficient, basis| {
                Some(resolve_lh_multiplier(coefficient, basis).map_or(0.0, ComputedLength::px))
            },
        )
        .unwrap_or(ComputedLengthPercentageOrCalc::Px(0.0)),
    };
    fold_resolved_calc(resolved)
}

/// A resolved `<length-percentage>` or `calc()` as a [`ComputedLengthPercentageOrCalc`]:
/// a `calc()` without a percentage folds to a length. `auto` and the sizing
/// keywords are no length; they fall back to zero.
fn fold_resolved_calc(resolved: ComputedLengthPercentageOrCalc) -> ComputedLengthPercentageOrCalc {
    match resolved {
        ComputedLengthPercentageOrCalc::Percent(percent) => {
            ComputedLengthPercentageOrCalc::Percent(percent)
        }
        ComputedLengthPercentageOrCalc::Calc(calc) if calc.percent != 0.0 => {
            ComputedLengthPercentageOrCalc::Calc(calc)
        }
        ComputedLengthPercentageOrCalc::Calc(calc) => ComputedLengthPercentageOrCalc::Px(calc.px),
        ComputedLengthPercentageOrCalc::Px(px) => ComputedLengthPercentageOrCalc::Px(px),
    }
}

/// Absolutize **only `margin-*`** specified `<length-percentage> | auto`.
///
/// This has the same shape as [`resolve_length_percentage_or_auto`]: pass the
/// `Auto` keyword through, and delegate `<length-percentage>` to
/// [`resolve_length_percentage`]. But it **does not intercept `Lh`/`Rlh`**.
/// When the basis (`normal`) cannot be resolved, that delegate ([`resolve_length_percentage`]) returns
/// `Px(0.0)`. This is precisely margin's specified initial value (CSS Box 3
/// §3.1), unlike the `Auto` fallback for `width`/`height` in
/// [`resolve_length_percentage_or_auto`]. For margins, `Auto` is neither the
/// correct initial nor harmless: it triggers real auto-margin centering in
/// taffy. Do not change the shared public resolver's fallback for margins:
/// that would also change behavior for its width/height callers and any future
/// callers. Keep the margin-specific change in this function.
#[doc(hidden)]
pub fn resolve_margin_length_or_auto(
    specified: LengthOrAuto,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLengthPercentageOrAuto {
    match specified {
        LengthOrAuto::Math(value) => {
            match resolve_length_percentage_or_auto(
                LengthOrAuto::Math(value),
                font_size,
                own_line_height,
                ctx,
            ) {
                ComputedLengthPercentageOrAuto::Auto => ComputedLengthPercentageOrAuto::Px(0.0),
                other => other,
            }
        }
        LengthOrAuto::Auto => ComputedLengthPercentageOrAuto::Auto,
        LengthOrAuto::Calc(value) => ComputedLengthPercentageOrAuto::Calc(value),
        // An `lh` term without a basis falls back to the margin's initial
        // value, as a plain `lh` margin does.
        LengthOrAuto::RelativeCalc(value) => {
            resolve_relative_calc(value, font_size, own_line_height, ctx)
                .map(ComputedLengthPercentageOrAuto::from)
                .unwrap_or(ComputedLengthPercentageOrAuto::Px(0.0))
        }
        // Only `width` / `inline-size` parse the sizing keywords; a margin
        // never holds one.
        LengthOrAuto::MinContent
        | LengthOrAuto::MaxContent
        | LengthOrAuto::FitContent
        | LengthOrAuto::FitContentOf(_)
        | LengthOrAuto::Stretch => ComputedLengthPercentageOrAuto::Px(0.0),
        LengthOrAuto::Length(len) => {
            match resolve_length_percentage(len, font_size, own_line_height, ctx) {
                ComputedLengthPercentage::Px(v) => ComputedLengthPercentageOrAuto::Px(v),
                ComputedLengthPercentage::Percent(p) => ComputedLengthPercentageOrAuto::Percent(p),
            }
        }
    }
}

/// Absolutize specified `line-height` (**phase 3 / phase 2.5**, using
/// this node's basis; see the caller's "phase 2.5" documentation in
/// [`crate::specified::SpecifiedValues::finalize`] and
/// [`crate::specified::SpecifiedValues::finalize_as_root`]).
///
/// - Pass `normal` / `<number>` through. Keeping `<number>` in the computed
///   layer matters: children inherit the number and multiply by **their own**
///   font-size.
/// - Absolutize `<percentage>` against **this element's** computed font-size:
///   CSS Inline 3 §5.1 (<https://www.w3.org/TR/css-inline-3/#propdef-line-height>)
///   "Percentages: computed relative to 1em" + CSS Values 4 §6.1.1 `em`
///   (<https://www.w3.org/TR/css-values-4/#em>) "Equal to the computed value of
///   the font-size property of the element on which it is used."
/// - Absolutize `<length>` (other than `Lh` / `Rlh`) under the same rules as
///   [`resolve_length`].
///
/// # `Length::Lh` — self-reference
///
/// `line-height: 1lh` would use this element's computed line-height as its
/// own value. `lh` always means "the element on which it is used", so this
/// self-reference occurs on **every element**.
/// CSS Values 4 §6.1.1 "Font-relative Lengths"
/// (<https://www.w3.org/TR/css-values-4/#font-relative-lengths>) verbatim:
/// "Similarly, when lh or rlh units are used in the value of the line-height
/// property or font-\* properties on the element they refer to, they resolve
/// against the computed line-height and font metrics of the parent
/// element—or the computed metrics corresponding to the initial values of
/// the font and line-height properties, if the element has no parent."
///
/// The caller has already absolutized the **parent's** line-height with
/// [`used_line_height_length`] and passed it as `self_reference_basis`. For a
/// parentless root, pass the initial font's measured `normal` line height, or
/// `None` when it cannot be measured. If the basis is `None`, return
/// line-height's own initial, **`normal`** ([`ComputedLineHeight::Normal`]).
/// As with the 0px fallback in [`resolve_length_percentage`], treat an
/// unresolvable declaration like an absent one, using line-height's own
/// natural "unspecified" value.
///
/// # `Length::Rlh` — tree-global constant, not self-reference (unlike `Lh`)
///
/// Although the quote above mentions "lh or rlh" together, this crate
/// does **not** generally treat `rlh` as self-referential. By definition it
/// is "Equal to the value of the lh unit **on the root element**", a tree-global
/// constant independent of the declaring node. A cycle can arise only when
/// the declaration is on the root itself. The root case is handled by
/// [`crate::specified::SpecifiedValues::finalize_as_root`], whose `ctx`
/// sets `root_line_height` to the initial font's measured `normal` line
/// height (or `None`), the same basis as for `lh`. On a **non-root** node,
/// `line-height: 1rlh` simply refers to the already resolved root node.
/// Like `rlh` in a box property, use `ctx.root_line_height` directly;
/// `self_reference_basis` is the **parent's** line-height and would contradict
/// the definition of `rlh`. The quote's "Similarly" prescribes the same
/// fallback when a self-reference exists; it does not require using the
/// parent basis when `rlh` has no cycle.
#[doc(hidden)]
pub fn resolve_line_height(
    specified: LineHeight,
    font_size: ComputedLength,
    self_reference_basis: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedLineHeight {
    match specified {
        LineHeight::Normal => ComputedLineHeight::Normal,
        LineHeight::Number(n) => ComputedLineHeight::Number(n),
        LineHeight::Length(Length::Lh(v)) => match resolve_lh_multiplier(v, self_reference_basis) {
            Some(c) => ComputedLineHeight::Length(c),
            None => ComputedLineHeight::Normal,
        },
        LineHeight::Length(Length::Rlh(v)) => {
            match resolve_lh_multiplier(v, ctx.root_line_height) {
                Some(c) => ComputedLineHeight::Length(c),
                None => ComputedLineHeight::Normal,
            }
        }
        // A percentage and an `em` are both relative to the element's own
        // font size (CSS Inline 3 §5.1), and an `lh` term to the parent's
        // line height. An `lh` term without that basis leaves the value
        // unresolvable, as a plain `lh` is; a sum is clamped to `[0,∞]`.
        LineHeight::Calc(calc) => {
            match resolve_relative_calc_against_basis(calc, font_size, self_reference_basis, ctx) {
                Some(px) => ComputedLineHeight::Length(ComputedLength(px)),
                None => ComputedLineHeight::Normal,
            }
        }
        LineHeight::Length(len) => ComputedLineHeight::Length(match len {
            // CSS Inline 3 §5.1 "Percentages: computed relative to 1em" —
            // Absolutize percentages against the declaring element's computed
            // font-size; do not use `resolve_length`'s grammar-unreachable
            // 0px arm.
            Length::Percent(p) => ComputedLength(font_size.0 * p / 100.0),
            // `Lh` / `Rlh` were handled above, so `other` cannot contain
            // either (and `own_line_height: None` is a dead argument).
            other => resolve_length(other, font_size, None, ctx),
        }),
    }
}

/// Absolutize one specified `border-*` side (**phase 3**, using this
/// node's basis).
///
/// Absolutize `width`; pass through the specified `style` / `color` keywords.
///
/// # Style gating belongs in the computed layer
///
/// If `style` is `none` or `hidden`, `width` becomes **0px**. The CSS
/// Backgrounds 3 §3.3 "Line Thickness: the border-width properties"
/// (<https://www.w3.org/TR/css-backgrounds-3/#border-width>) propdef table says
/// "Computed value: absolute length, snapped as a border width; zero if the
/// border style is `none` or `hidden`". This is a **computed-layer**, not
/// used-layer, requirement in the **TR version** (see "version marker" below).
///
/// **Spec tension (do not silently resolve it)**: the non-normative Note in
/// §3.3 says "Although the initial width is medium, the initial style is none;
/// therefore the used initial width is 0." It describes the **used** layer,
/// whereas the normative propdef table names the **computed** layer. The
/// normative table governs.
///
/// **Version marker**: the statement above is from the TR version
/// (<https://www.w3.org/TR/css-backgrounds-3/#border-width>). The ED
/// (<https://drafts.csswg.org/css-backgrounds-3/#border-width>) moved this
/// gate from the **computed layer to the resolved/used layer** under CSSWG
/// [Issue 11494](https://github.com/w3c/csswg-drafts/issues/11494).
/// It removed "zero if the border style is `none` or `hidden`" from the
/// Computed value row and instead added:
/// "The resolved value for the border-width properties is the used value.
/// If the border-style corresponding to a given border-width is none or
/// hidden, then the used width is 0." **This function follows the TR, not yet
/// the ED.** The TR is the current Recommendation-track version; timing for
/// ED adoption in the W3C process is unknown. Priority is low: current
/// paged-media paths yield a resolved zero under either version, with only
/// the "by computed value" animation interpolation starting point differing.
/// Moving this gate from the computed layer to the used layer would also
/// require bringing back a `used_border_width` equivalent in raikiri-dom.
/// That change is outside this issue; do not make it without a decision.
///
/// **This function is the sole source of gating for both element and page
/// paths.** Previously raikiri-dom's `layout.rs` applied the same gate a layer
/// later with its `used_border_width` helper. It was removed when `layout.rs`
/// moved to consuming [`ComputedBorder`]. Do not reimplement the decision
/// downstream: duplicate spec rules can drift when only one is updated.
///
/// The page path (`@page`) carries a bag of `PropertyValue`s.
/// Phase 3 in [`crate::page::cascade_page`] reassembles `border-*-width`
/// longhands into [`Border`] and **funnels them through this function**;
/// do not repeat `matches!(style, None | Hidden)` on the page path.
/// Longhands lack color, so the caller supplies a placeholder, but this
/// function does not read color to determine width. For an **undeclared**
/// `border-*-style`, use [`crate::specified::INITIAL_BORDER`]'s `style` (= `none`).
/// CSS Paged Media 3 §6 "Page Properties"
/// <https://www.w3.org/TR/css-page-3/#page-properties> says "both the page context
/// and the margin context have a computed value for every property".
///
/// # CAVEAT: border-image
///
/// CSS Backgrounds 3 §3.2 "Line Patterns: the border-style properties"
/// (<https://www.w3.org/TR/css-backgrounds-3/#border-style>) defines `none`:
/// "No border. Color and width are ignored (i.e., the border has width 0). Note
/// this means that the initial value of `border-image-width` will also resolve to
/// zero." This agrees with the §3.3 Computed value row, without a border-image
/// exception: a `<number>` `border-image-width` multiplies this gated width,
/// so a border image with `border-style: none` is drawn only with explicit
/// lengths.
/// `own_line_height` is the basis of this border's element, already absolutized
/// by the caller through [`used_line_height_length`]. It resolves
/// `border-*-width: 1lh` (same contract as [`resolve_length`]). If it is `None`
/// because `normal` cannot be resolved, `resolve_length` returns `0px`.
#[doc(hidden)]
pub fn resolve_border(
    specified: Border,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> ComputedBorder {
    resolve_border_with_width_provenance(specified, font_size, own_line_height, false, ctx)
}

/// Resolve a border while retaining a width that is already a computed value.
///
/// Explicit CSS-wide inheritance lifts the parent's computed width back into
/// `Length::Px` for staging. That width must not be snapped a second time, but
/// the current border's `none` / `hidden` style still gates it to zero.
pub(crate) fn resolve_border_with_width_provenance(
    specified: Border,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    width_is_computed: bool,
    ctx: &ResolveContext,
) -> ComputedBorder {
    // `matches!` + else: pass the specified width through for any unknown
    // future `BorderStyle` variant, treating it as visible. This fail-safe
    // prevents a newly added visible style from silently getting zero width.
    // Downstream `layout.rs` consumes the result without repeating the gate.
    let width = if matches!(specified.style, BorderStyle::None | BorderStyle::Hidden) {
        ComputedLength::ZERO
    } else {
        resolve_border_width_with_provenance(
            specified.width,
            font_size,
            own_line_height,
            width_is_computed,
            ctx,
        )
    };
    ComputedBorder {
        width,
        style: specified.style,
        color: specified.color,
    }
}

/// Resolve a border width and snap authored values to the device-pixel grid.
///
/// `width_is_computed` preserves inherited widths that were staged back into
/// [`Length::Px`], avoiding a second snap during page or element finalization.
pub(crate) fn resolve_border_width_with_provenance(
    specified: Length,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    width_is_computed: bool,
    ctx: &ResolveContext,
) -> ComputedLength {
    let width = resolve_length(specified, font_size, own_line_height, ctx);
    match (width_is_computed, ctx.border_width_device_scale) {
        (true, _) => width,
        (false, Some(scale)) => snap_border_width_to_device_pixels(width, scale),
        (false, None) => width,
    }
}

/// Snap an absolute border width to the device-pixel grid, returning CSS px.
///
/// CSS Values 4 §6 (“Snap a length as a border width”) keeps zero at zero,
/// rounds positive widths below one device pixel up to one device pixel, and
/// floors larger widths to an integer number of device pixels.
fn snap_border_width_to_device_pixels(width: ComputedLength, scale: f32) -> ComputedLength {
    let css_px = width.px();
    let scale = f64::from(scale);
    let device_px = f64::from(css_px) * scale;
    if css_px <= 0.0 || !device_px.is_finite() || device_px <= 0.0 {
        return width;
    }
    let snapped_device_px = if device_px < 1.0 {
        1.0
    } else {
        device_px.floor()
    };
    ComputedLength((snapped_device_px / scale) as f32)
}

// ---------------------------------------------------------------------------
// Lift computed → specified values (inheritance seeds)
// ---------------------------------------------------------------------------

/// **Lift** the parent's computed `font-size` into specified form to seed
/// inheritance.
///
/// In the three-phase pipeline, phase 1 stages winners in specified types, so
/// an inherited computed value must be converted back to specified form.
/// CSS Values 4 §6 (<https://www.w3.org/TR/css-values-4/#lengths>) permits
/// representing a computed length in any absolute unit. Representing it in
/// px is a **value-preserving identity conversion**, so this lift is lossless.
///
/// `Px` is also a **fixed point** of absolutization ([`resolve_font_size`]'s
/// `Px` arm is the identity). Passing the lifted value through **phase 2**
/// cannot apply it twice. Font-size is absolutized in phase 2, not phase 3:
/// phase-3 resolvers (`resolve_length` and others) use the computed font-size
/// of this node, established by phase 2, as their basis.
///
/// ```
/// use raikiri_style::{ComputedLength, ResolveContext, lift_font_size, resolve_font_size};
///
/// let ctx = ResolveContext::initial();
/// let inherited = ComputedLength(24.0);
///
/// // Lift → absolutize is an identity round trip (`Px` is a fixed point).
/// let lifted = lift_font_size(inherited);
/// assert_eq!(resolve_font_size(lifted, ComputedLength(16.0), None, &ctx), inherited);
/// ```
#[doc(hidden)]
pub fn lift_font_size(computed: ComputedLength) -> Length {
    Length::Px(computed.0)
}

/// **Lift** the parent's computed `line-height` into specified form to
/// seed inheritance.
///
/// As with [`lift_font_size`], all **three variants** of [`ComputedLineHeight`]
/// lift losslessly:
///
/// - `Length(30px)` remains `30px` through phase 3. A child with a smaller
///   font-size inherits **the same 30px**, rather than resolving the original
///   percentage again. CSS Inline 3 §5.1
///   (<https://www.w3.org/TR/css-inline-3/#propdef-line-height>) specifies
///   "Computed value: … a computed `&lt;length&gt;` value": the percentage is resolved
///   on the declaring element, then the child inherits that length.
///   **Do not re-resolve it against the child's font-size.**
/// - `Number(1.5)` passes through and multiplies the child's own font-size.
/// - `Normal` passes through as a keyword for used-value resolution.
///
/// ```
/// use raikiri_style::{
///     ComputedLength, ComputedLineHeight, ResolveContext, lift_line_height,
///     resolve_line_height,
/// };
/// use raikiri_style::property::{Length, LineHeight};
///
/// let ctx = ResolveContext::initial();
///
/// // Resolve `line-height: 150%` on its declaring element (20px font-size) → 30px.
/// let declared = resolve_line_height(
///     LineHeight::Length(Length::Percent(150.0)),
///     ComputedLength(20.0),
///     None,
///     &ctx,
/// );
/// assert_eq!(declared, ComputedLineHeight::Length(ComputedLength(30.0)));
///
/// // Child (10px font-size) inherits the **same** 30px, not 15px.
/// let child = resolve_line_height(lift_line_height(declared), ComputedLength(10.0), None, &ctx);
/// assert_eq!(child, ComputedLineHeight::Length(ComputedLength(30.0)));
/// ```
#[doc(hidden)]
pub fn lift_line_height(computed: ComputedLineHeight) -> LineHeight {
    match computed {
        ComputedLineHeight::Normal => LineHeight::Normal,
        ComputedLineHeight::Number(n) => LineHeight::Number(n),
        ComputedLineHeight::Length(l) => LineHeight::Length(Length::Px(l.0)),
    }
}

/// Lift a computed length-percentage back to its specified `Length` form.
///
/// Percentages remain unresolved, so this is a fixed-point operation for both
/// variants of [`ComputedLengthPercentage`].
#[doc(hidden)]
pub fn lift_length_percentage(computed: ComputedLengthPercentage) -> Length {
    match computed {
        ComputedLengthPercentage::Px(v) => Length::Px(v),
        ComputedLengthPercentage::Percent(p) => Length::Percent(p),
    }
}

/// Lift a computed [`ComputedLengthPercentageOrCalc`] back into the
/// specified-layer [`LengthPercentageOrCalc`] (the sibling of
/// [`lift_length_percentage`]).
#[doc(hidden)]
pub fn lift_length_percentage_or_calc(
    computed: ComputedLengthPercentageOrCalc,
) -> LengthPercentageOrCalc {
    match computed {
        ComputedLengthPercentageOrCalc::Px(v) => LengthPercentageOrCalc::Length(Length::Px(v)),
        ComputedLengthPercentageOrCalc::Percent(p) => {
            LengthPercentageOrCalc::Length(Length::Percent(p))
        }
        ComputedLengthPercentageOrCalc::Calc(calc) => LengthPercentageOrCalc::Calc(calc),
    }
}

/// Lift a computed `<position>` back to its specified form. Each offset keeps
/// its edge and its percentage, so a lift followed by absolutization gives the
/// computed value again.
pub(crate) fn lift_css_position(computed: ComputedCssPosition) -> CssPosition {
    CssPosition {
        horizontal: lift_css_position_offset(computed.horizontal),
        vertical: lift_css_position_offset(computed.vertical),
    }
}

/// Lift one computed offset of a `<position>` back to its specified form, as
/// [`lift_css_position`] does for both axes.
pub(crate) fn lift_css_position_offset(computed: ComputedCssPositionOffset) -> CssPositionOffset {
    match computed {
        ComputedCssPositionOffset::Start(v) => CssPositionOffset::Start(lift_length_percentage(v)),
        ComputedCssPositionOffset::End(v) => CssPositionOffset::End(lift_length_percentage(v)),
        ComputedCssPositionOffset::Calc(calc) => CssPositionOffset::Calc(calc),
        ComputedCssPositionOffset::Compared(compared) => CssPositionOffset::Compared(compared),
    }
}

/// Lift a computed `background-size` back to its specified form. An axis
/// takes only `<length-percentage>` or `auto`, so a sizing keyword, which the
/// computed axis type holds for other properties, reads back as `auto`.
pub(crate) fn lift_background_size(computed: ComputedBackgroundSize) -> BackgroundSize {
    fn axis(computed: ComputedLengthPercentageOrAuto) -> LengthOrAuto {
        match computed {
            ComputedLengthPercentageOrAuto::Px(v) => LengthOrAuto::Length(Length::Px(v)),
            ComputedLengthPercentageOrAuto::Percent(p) => LengthOrAuto::Length(Length::Percent(p)),
            ComputedLengthPercentageOrAuto::Calc(calc) => LengthOrAuto::Calc(calc),
            ComputedLengthPercentageOrAuto::Math(value) => {
                LengthOrAuto::Math(crate::property::LengthMath::from_computed(&value))
            }
            ComputedLengthPercentageOrAuto::Auto
            | ComputedLengthPercentageOrAuto::MinContent
            | ComputedLengthPercentageOrAuto::MaxContent
            | ComputedLengthPercentageOrAuto::FitContent
            | ComputedLengthPercentageOrAuto::FitContentOf(_)
            | ComputedLengthPercentageOrAuto::Stretch => LengthOrAuto::Auto,
        }
    }
    match computed {
        ComputedBackgroundSize::Explicit { width, height } => BackgroundSize::Explicit {
            width: axis(width),
            height: axis(height),
        },
        ComputedBackgroundSize::Cover => BackgroundSize::Cover,
        ComputedBackgroundSize::Contain => BackgroundSize::Contain,
    }
}

/// Lift the computed `box-shadow` list back to its specified form.
pub(crate) fn lift_box_shadow(computed: &[ComputedBoxShadowItem]) -> Arc<Vec<BoxShadowItem>> {
    if computed.is_empty() {
        return crate::property::empty_box_shadow_list();
    }
    Arc::new(
        computed
            .iter()
            .map(|item| BoxShadowItem {
                offset_x: Length::Px(item.offset_x.0),
                offset_y: Length::Px(item.offset_y.0),
                blur_radius: Length::Px(item.blur_radius.0),
                spread_radius: Length::Px(item.spread_radius.0),
                color: item.color,
                inset: item.inset,
            })
            .collect(),
    )
}

/// Lift the computed `transform` function list back to its specified form.
pub(crate) fn lift_transform(
    computed: &[ComputedTransformFunction],
) -> Arc<Vec<TransformFunction>> {
    if computed.is_empty() {
        return crate::property::empty_transform_list();
    }
    Arc::new(
        computed
            .iter()
            .copied()
            .filter_map(lift_transform_function)
            .collect(),
    )
}

/// Lift a computed `translate`, `rotate` or `scale` back to its specified form.
pub(crate) fn lift_individual_transform(
    computed: Option<ComputedTransformFunction>,
) -> Option<TransformFunction> {
    computed.and_then(lift_transform_function)
}

/// The specified form of a computed transform function; `None` for the
/// offset transform, which no specified function stands for.
fn lift_transform_function(function: ComputedTransformFunction) -> Option<TransformFunction> {
    Some(match function {
        ComputedTransformFunction::Matrix(m) => TransformFunction::Matrix(m),
        ComputedTransformFunction::Translate(x, y) => TransformFunction::Translate(
            lift_length_percentage_or_calc(x),
            lift_length_percentage_or_calc(y),
        ),
        ComputedTransformFunction::TranslateX(x) => {
            TransformFunction::TranslateX(lift_length_percentage_or_calc(x))
        }
        ComputedTransformFunction::TranslateY(y) => {
            TransformFunction::TranslateY(lift_length_percentage_or_calc(y))
        }
        ComputedTransformFunction::Scale(x, y) => TransformFunction::Scale(x, y),
        ComputedTransformFunction::ScaleX(x) => TransformFunction::ScaleX(x),
        ComputedTransformFunction::ScaleY(y) => TransformFunction::ScaleY(y),
        ComputedTransformFunction::Rotate(a) => TransformFunction::Rotate(a),
        ComputedTransformFunction::Skew(x, y) => TransformFunction::Skew(x, y),
        ComputedTransformFunction::SkewX(x) => TransformFunction::SkewX(x),
        ComputedTransformFunction::SkewY(y) => TransformFunction::SkewY(y),
        ComputedTransformFunction::OffsetPath => return None,
    })
}

/// Lift a computed `offset-position` back to its specified form.
pub(crate) fn lift_offset_position(computed: ComputedOffsetPosition) -> OffsetPosition {
    match computed {
        ComputedOffsetPosition::Normal => OffsetPosition::Normal,
        ComputedOffsetPosition::Auto => OffsetPosition::Auto,
        ComputedOffsetPosition::Position(position) => {
            OffsetPosition::Position(lift_css_position(position))
        }
    }
}

/// Lift a computed `offset-anchor` back to its specified form.
pub(crate) fn lift_offset_anchor(computed: ComputedOffsetAnchor) -> OffsetAnchor {
    match computed {
        ComputedOffsetAnchor::Auto => OffsetAnchor::Auto,
        ComputedOffsetAnchor::Position(position) => {
            OffsetAnchor::Position(lift_css_position(position))
        }
    }
}

/// Lift a computed `flex-basis` back to its specified form, keeping each
/// keyword and the mixed `calc()` as they are.
pub(crate) fn lift_flex_basis(computed: ComputedFlexBasis) -> FlexBasisValue {
    match computed {
        ComputedFlexBasis::Auto => FlexBasisValue::Auto,
        ComputedFlexBasis::Content => FlexBasisValue::Content,
        ComputedFlexBasis::MinContent => FlexBasisValue::MinContent,
        ComputedFlexBasis::MaxContent => FlexBasisValue::MaxContent,
        ComputedFlexBasis::FitContent => FlexBasisValue::FitContent,
        ComputedFlexBasis::Stretch => FlexBasisValue::Stretch,
        ComputedFlexBasis::Px(v) => FlexBasisValue::Length(Length::Px(v)),
        ComputedFlexBasis::Percent(p) => FlexBasisValue::Length(Length::Percent(p)),
        ComputedFlexBasis::Calc(calc) => FlexBasisValue::Calc(calc),
    }
}

/// Lift a computed `contain-intrinsic-width` / `-height` back to its specified
/// form.
pub(crate) fn lift_contain_intrinsic_size(
    computed: ComputedContainIntrinsicSize,
) -> ContainIntrinsicSize {
    ContainIntrinsicSize {
        auto: computed.auto,
        length: computed
            .length
            .map(|length| ContainIntrinsicLength::Length(Length::Px(length.px()))),
    }
}

/// Lift a computed `row-gap` / `column-gap` back to its specified form,
/// keeping `normal` a keyword.
pub(crate) fn lift_length_percentage_or_normal(
    computed: ComputedLengthPercentageOrNormal,
) -> LengthOrNormal {
    match computed {
        ComputedLengthPercentageOrNormal::Normal => LengthOrNormal::Normal,
        ComputedLengthPercentageOrNormal::Px(v) => LengthOrNormal::Length(Length::Px(v)),
        ComputedLengthPercentageOrNormal::Percent(p) => LengthOrNormal::Length(Length::Percent(p)),
        ComputedLengthPercentageOrNormal::Calc(calc) => {
            LengthOrNormal::Calc(LengthPercentageOrCalc::Calc(calc))
        }
    }
}

/// Lift a computed `<track-breadth>` back to its specified form, keeping the
/// keywords, the `fr` number and the mixed `calc()` as they are.
fn lift_grid_track_breadth(computed: ComputedGridTrackBreadth) -> GridTrackBreadth {
    match computed {
        ComputedGridTrackBreadth::Px(v) => GridTrackBreadth::Length(Length::Px(v)),
        ComputedGridTrackBreadth::Percent(p) => GridTrackBreadth::Length(Length::Percent(p)),
        ComputedGridTrackBreadth::Calc(calc) => {
            GridTrackBreadth::Calc(LengthPercentageOrCalc::Calc(calc))
        }
        ComputedGridTrackBreadth::Flex(f) => GridTrackBreadth::Flex(f),
        ComputedGridTrackBreadth::MinContent => GridTrackBreadth::MinContent,
        ComputedGridTrackBreadth::MaxContent => GridTrackBreadth::MaxContent,
        ComputedGridTrackBreadth::Auto => GridTrackBreadth::Auto,
    }
}

/// Lift the computed minimum of a `minmax()` back to an `<inflexible-breadth>`.
/// The grammar keeps `<flex>` out of a minimum, so a computed minimum is never
/// flexible; `auto` stands in for that case.
fn lift_grid_inflexible_breadth(computed: ComputedGridTrackBreadth) -> GridInflexibleBreadth {
    match computed {
        ComputedGridTrackBreadth::Px(v) => GridInflexibleBreadth::Length(Length::Px(v)),
        ComputedGridTrackBreadth::Percent(p) => GridInflexibleBreadth::Length(Length::Percent(p)),
        ComputedGridTrackBreadth::Calc(calc) => {
            GridInflexibleBreadth::Calc(LengthPercentageOrCalc::Calc(calc))
        }
        ComputedGridTrackBreadth::MinContent => GridInflexibleBreadth::MinContent,
        ComputedGridTrackBreadth::MaxContent => GridInflexibleBreadth::MaxContent,
        ComputedGridTrackBreadth::Flex(_) | ComputedGridTrackBreadth::Auto => {
            GridInflexibleBreadth::Auto
        }
    }
}

/// Lift a computed `<track-size>` back to its specified form.
fn lift_grid_track_size(computed: ComputedGridTrackSize) -> GridTrackSize {
    match computed {
        ComputedGridTrackSize::Breadth(breadth) => {
            GridTrackSize::Breadth(lift_grid_track_breadth(breadth))
        }
        ComputedGridTrackSize::MinMax(min, max) => GridTrackSize::MinMax(
            lift_grid_inflexible_breadth(min),
            lift_grid_track_breadth(max),
        ),
        ComputedGridTrackSize::FitContent(limit) => {
            GridTrackSize::FitContent(lift_length_percentage(limit))
        }
    }
}

/// Lift a computed `grid-template-columns` / `grid-template-rows` back to its
/// specified form. The line names and the `repeat()` counts carry over as they
/// are.
pub(crate) fn lift_grid_template_tracks(
    computed: &ComputedGridTemplateTracks,
) -> GridTemplateTracks {
    match computed {
        ComputedGridTemplateTracks::None => GridTemplateTracks::None,
        ComputedGridTemplateTracks::List(list) => {
            let components = list
                .components
                .iter()
                .map(|component| match component {
                    ComputedGridTrackListComponent::Size(size) => {
                        GridTrackListComponent::Size(lift_grid_track_size(*size))
                    }
                    ComputedGridTrackListComponent::Repeat(repeat) => {
                        GridTrackListComponent::Repeat(GridTrackRepeat {
                            count: repeat.count,
                            line_names: repeat.line_names.clone(),
                            tracks: lift_grid_track_sizes(&repeat.tracks),
                        })
                    }
                })
                .collect();
            GridTemplateTracks::List(Arc::new(GridTrackList {
                line_names: list.line_names.clone(),
                components,
            }))
        }
    }
}

/// Lift a run of computed `<track-size>`s back to their specified form.
fn lift_grid_track_sizes(computed: &[ComputedGridTrackSize]) -> Vec<GridTrackSize> {
    computed.iter().copied().map(lift_grid_track_size).collect()
}

/// Lift a computed `grid-auto-columns` / `grid-auto-rows` back to its specified
/// form.
pub(crate) fn lift_grid_auto_track_list(
    computed: &[ComputedGridTrackSize],
) -> Arc<Vec<GridTrackSize>> {
    Arc::new(lift_grid_track_sizes(computed))
}

/// Lift a computed `text-indent` value into its inherited staging form.
///
/// The parent's `em` term has already been resolved, so a mixed calc is copied
/// with `em: 0` and must not be re-resolved against the child's font size.
#[doc(hidden)]
pub fn lift_text_indent(computed: ComputedTextIndent) -> TextIndentLength {
    match computed {
        ComputedTextIndent::Px(v) => TextIndentLength::Length(Length::Px(v)),
        ComputedTextIndent::Percent(p) => TextIndentLength::Length(Length::Percent(p)),
        ComputedTextIndent::Calc(value) => TextIndentLength::Calc(LengthPercentageCalc {
            percent: value.percent,
            px: value.px,
            em: 0.0,
            ch: 0.0,
        }),
    }
}

/// Lift a computed `text-underline-offset` into its specified form.
///
/// A length is already absolute and a percentage stays relative, so both
/// round trip. A mixed calc is copied with its `em` term at zero because it
/// was resolved against the declaring element's font size.
pub(crate) fn lift_text_underline_offset(
    computed: ComputedTextUnderlineOffset,
) -> TextUnderlineOffset {
    match computed {
        ComputedTextUnderlineOffset::Auto => TextUnderlineOffset::Auto,
        ComputedTextUnderlineOffset::Length(value) => {
            TextUnderlineOffset::Length(Length::Px(value.px()))
        }
        ComputedTextUnderlineOffset::Percent(percent) => {
            TextUnderlineOffset::Length(Length::Percent(percent))
        }
        ComputedTextUnderlineOffset::Calc(value) => {
            TextUnderlineOffset::Calc(LengthPercentageCalc {
                percent: value.percent,
                px: value.px,
                em: 0.0,
                ch: 0.0,
            })
        }
    }
}

/// Lift a computed `text-decoration-thickness` into its specified form.
pub(crate) fn lift_text_decoration_thickness(
    computed: ComputedTextDecorationThickness,
) -> TextDecorationThickness {
    match computed {
        ComputedTextDecorationThickness::Auto => TextDecorationThickness::Auto,
        ComputedTextDecorationThickness::FromFont => TextDecorationThickness::FromFont,
        ComputedTextDecorationThickness::Length(px) => {
            TextDecorationThickness::Length(Length::Px(px.px()))
        }
    }
}

/// Lift a computed `text-decoration-inset` into its specified form.
pub(crate) fn lift_text_decoration_inset(
    computed: ComputedTextDecorationInset,
) -> TextDecorationInset {
    match computed {
        ComputedTextDecorationInset::Auto => TextDecorationInset::Auto,
        ComputedTextDecorationInset::Lengths { start, end } => TextDecorationInset::Lengths {
            start: Length::Px(start.px()),
            end: Length::Px(end.px()),
        },
    }
}

/// **Lift** the parent's computed `letter-spacing` / `word-spacing` into
/// specified form to seed inheritance.
///
/// This has the same lossless fixed-point property as [`lift_font_size`].
/// [`resolve_length_or_normal`]'s `Length` branch delegates to
/// [`resolve_length`], whose `Px` arm is the identity:
/// `ComputedLength(v) -> Length::Px(v)` passes unchanged through phase 3.
///
/// Unlike [`lift_line_height`], this cannot restore `Normal`:
/// `letter-spacing: normal` and `word-spacing: normal` already compute to zero
/// (an absolute length; see [`resolve_length_or_normal`]). This resolver
/// maps `normal` to zero (see [`resolve_length_or_normal`] for details). No `Normal` keyword
/// survives in the computed layer to identify the original declaration.
/// By contrast, [`ComputedLineHeight`] retains its `Normal` variant.
///
/// ```
/// use raikiri_style::{ComputedLength, ResolveContext, lift_length_or_normal, resolve_length_or_normal};
/// use raikiri_style::property::LengthOrNormal;
///
/// let ctx = ResolveContext::initial();
/// let inherited = ComputedLength(2.0);
///
/// // Lift → absolutize is an identity round trip (`Px` is a fixed point).
/// let lifted = lift_length_or_normal(inherited);
/// assert_eq!(
///     resolve_length_or_normal(lifted, ComputedLength(16.0), None, &ctx),
///     inherited
/// );
/// assert_eq!(lifted, LengthOrNormal::Length(raikiri_style::property::Length::Px(2.0)));
/// ```
#[doc(hidden)]
pub fn lift_length_or_normal(computed: ComputedLength) -> LengthOrNormal {
    LengthOrNormal::Length(Length::Px(computed.0))
}

/// Lift a parent's computed `letter-spacing` value for inheritance.
///
/// Any `em` term has already resolved against the parent, so a lifted mixed
/// calc uses only absolute px and percentage components.
#[doc(hidden)]
pub fn lift_letter_spacing(computed: ComputedLetterSpacing) -> LetterSpacingValue {
    match computed {
        ComputedLetterSpacing::Px(px) => LetterSpacingValue::Length(Length::Px(px)),
        ComputedLetterSpacing::Percent(percent) => {
            LetterSpacingValue::Length(Length::Percent(percent))
        }
        ComputedLetterSpacing::Calc(calc) => LetterSpacingValue::Calc(LengthPercentageCalc {
            percent: calc.percent,
            px: calc.px,
            em: 0.0,
            ch: 0.0,
        }),
    }
}

/// Lift an inherited computed `word-spacing` value back into the specified
/// staging shape without dropping percentages or mixed calc terms.
#[doc(hidden)]
pub fn lift_word_spacing(computed: ComputedWordSpacing) -> WordSpacingValue {
    lift_letter_spacing(computed)
}

/// **Lift** the parent's [`ComputedTabSize`] into specified [`TabSize`]
/// for inheritance; as with [`lift_line_height`], this is lossless and stable.
///
/// - `Number(n)` → `TabSize::Number(n)`. The `Number` arm of
///   [`resolve_tab_size`] is the identity, so this is a fixed point.
/// - `Length(l)` → `TabSize::Length(Length::Px(l.px()))`.
///   [`resolve_length`]'s `Px` arm is the identity, so this is a fixed point
///   for the same reason as [`lift_font_size`].
///
/// ```
/// use raikiri_style::{
///     ComputedLength, ComputedTabSize, ResolveContext, lift_tab_size, resolve_tab_size,
/// };
///
/// let ctx = ResolveContext::initial();
/// let font_size = ComputedLength(16.0);
///
/// // Lift → absolutize is an identity round trip (`Px` is a fixed point).
/// let inherited = ComputedTabSize::Length(ComputedLength(32.0));
/// let lifted = lift_tab_size(inherited);
/// assert_eq!(resolve_tab_size(lifted, font_size, None, &ctx), inherited);
///
/// // `Number` also passes through as a fixed point.
/// let inherited_number = ComputedTabSize::Number(4.0);
/// assert_eq!(
///     resolve_tab_size(lift_tab_size(inherited_number), font_size, None, &ctx),
///     inherited_number
/// );
/// ```
#[doc(hidden)]
pub fn lift_tab_size(computed: ComputedTabSize) -> TabSize {
    match computed {
        ComputedTabSize::Number(n) => TabSize::Number(n),
        ComputedTabSize::Length(l) => TabSize::Length(Length::Px(l.px())),
    }
}

/// **Lift** the parent's [`ComputedBorderSpacing`] into specified
/// [`BorderSpacingValue`] for inheritance. Like the `Length` arm of
/// [`lift_tab_size`], this is lossless and stable: [`resolve_length`]'s `Px`
/// arm is the identity and the lifted value is already clamped, so clamping
/// again is a no-op.
///
/// ```
/// use raikiri_style::{
///     ComputedBorderSpacing, ComputedLength, ResolveContext, lift_border_spacing,
///     resolve_border_spacing,
/// };
///
/// let ctx = ResolveContext::initial();
/// let font_size = ComputedLength(16.0);
///
/// // Lift → absolutize is an identity round trip (`Px` is fixed; clamping is a no-op).
/// let inherited = ComputedBorderSpacing {
///     horizontal: ComputedLength(10.0),
///     vertical: ComputedLength(20.0),
/// };
/// let lifted = lift_border_spacing(inherited);
/// assert_eq!(resolve_border_spacing(lifted, font_size, None, &ctx), inherited);
/// ```
#[doc(hidden)]
pub fn lift_border_spacing(computed: ComputedBorderSpacing) -> BorderSpacingValue {
    BorderSpacingValue {
        horizontal: Length::Px(computed.horizontal.px()),
        vertical: Length::Px(computed.vertical.px()),
        computed_lengths: Some([computed.horizontal.px(), computed.vertical.px()]),
    }
}

thread_local! {
    // Element resolution is synchronous. A nested resolution can only
    // conservatively disqualify its caller from viewport-independent reuse.
    pub(crate) static VIEWPORT_READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests;

/// The computed value of a `shape-outside` basic shape: each length absolute,
/// each percentage kept, as it resolves against the reference box in layout
/// (CSS Shapes 1 §3.1). A `path()` has no lengths to resolve.
pub(crate) fn resolve_basic_shape(
    shape: crate::property::BasicShape,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> crate::property::BasicShape {
    use crate::property::{
        BasicShape, CircleShape, EllipseShape, InsetBorderRadius, InsetShape, PolygonShape,
        RectShape, ShapeRadius, XywhShape,
    };
    let length = |specified: Length| match resolve_length_percentage(
        specified,
        font_size,
        own_line_height,
        ctx,
    ) {
        ComputedLengthPercentage::Px(v) => Length::Px(v),
        ComputedLengthPercentage::Percent(p) => Length::Percent(p),
    };
    let radius = |radius: Option<ShapeRadius>| match radius {
        Some(ShapeRadius::Length(specified)) => Some(ShapeRadius::Length(length(specified))),
        other => other,
    };
    let position = |position: Option<CssPosition>| {
        position
            .map(|p| lift_css_position(resolve_css_position(p, font_size, own_line_height, ctx)))
    };
    let border_radius = |radii: Option<InsetBorderRadius>| {
        radii.map(|radii| InsetBorderRadius {
            horizontal: radii.horizontal.map(length),
            vertical: radii.vertical.map(|vertical| vertical.map(length)),
        })
    };
    match shape {
        BasicShape::Inset(inset) => BasicShape::Inset(InsetShape {
            top: length(inset.top),
            right: length(inset.right),
            bottom: length(inset.bottom),
            left: length(inset.left),
            border_radius: border_radius(inset.border_radius),
        }),
        BasicShape::Rect(rect) => BasicShape::Rect(RectShape {
            top: rect.top.map(length),
            right: rect.right.map(length),
            bottom: rect.bottom.map(length),
            left: rect.left.map(length),
            border_radius: border_radius(rect.border_radius),
        }),
        BasicShape::Xywh(xywh) => BasicShape::Xywh(XywhShape {
            x: length(xywh.x),
            y: length(xywh.y),
            width: length(xywh.width),
            height: length(xywh.height),
            border_radius: border_radius(xywh.border_radius),
        }),
        BasicShape::Circle(circle) => BasicShape::Circle(CircleShape {
            radius: radius(circle.radius),
            position: position(circle.position),
        }),
        BasicShape::Ellipse(ellipse) => BasicShape::Ellipse(EllipseShape {
            radius_x: radius(ellipse.radius_x),
            radius_y: radius(ellipse.radius_y),
            position: position(ellipse.position),
        }),
        BasicShape::Polygon(polygon) => BasicShape::Polygon(PolygonShape {
            fill_rule: polygon.fill_rule,
            round: polygon.round.map(length),
            points: polygon
                .points
                .into_iter()
                .map(|(x, y)| (length(x), length(y)))
                .collect(),
        }),
        path => path,
    }
}
