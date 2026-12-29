//! The **staging representation** ([`SpecifiedValues`]) of cascade winners, and
//! their absolutization into [`ComputedValues`] (phase 2 + phase 2.5 + phase 3;
//! phase 2.5, line-height absolutization, was added later).
//!
//! # Why a staging representation is needed
//!
//! Lengths carried by cascade winners (`PropertyValue`) are **specified values**
//! and can contain `em` or `rem`. By contrast, [`ComputedValues`] contains only
//! **computed-value types** from phase 2 onward. [`SpecifiedValues`] represents
//! the state between them: all winners have been applied, but their values have
//! not yet been absolutized.
//!
//! As explained in the module docs for [`crate::resolve`], the reference
//! `font-size` for `padding: 2em` is known only **after every winner** for the
//! node has been applied. Absolutizing each winner as it is applied would make
//! the result depend on application order: if `font-size` were applied last,
//! the earlier `2em` would already have been fixed against the old reference.
//! **Absolutization must be a separate phase after applying the winners.**
//!
//! The cascade's winner application order itself is **deterministic**: it
//! traverses a slot array indexed by `PropertyKey` discriminant in ascending
//! order. The constraint above holds regardless of that order. The reference
//! `font-size` cannot be final until every winner has been applied.

use std::sync::Arc;

use smol_str::SmolStr;

use crate::computed::{
    ChFontKey, ComputedBackgroundLayer, ComputedBackgroundLists, ComputedBorderImage,
    ComputedMaskLayer, ComputedMaskLists, ComputedValues, ContentSizeKeyword, FontSizeKeywordInfo,
    RunningTemplate, VerticalLogicalSize, initial_background_layers, initial_mask_layers,
};
use crate::property::{
    AlignSelfValue, AspectRatioValue, BORDER_IMAGE_OUTSET_INITIAL, BORDER_IMAGE_WIDTH_INITIAL,
    BORDER_WIDTH_MEDIUM_PX, BackgroundAttachment, BackgroundImage, BackgroundLayerSpec,
    BackgroundRepeat, BackgroundSize, Border, BorderCollapseValue, BorderColor,
    BorderImageOutsetSide, BorderImageRepeat, BorderImageSlice, BorderImageWidthSide, BorderRadius,
    BorderShape, BorderSpacingValue, BorderStyle, BoxDecorationBreak, BoxShadowItem, BoxSizing,
    BreakBetween, BreakInside, CaptionSideValue, ClearValue, ClipPath, ColumnCountValue,
    ColumnFillValue, ColumnSpanValue, ColumnWidthValue, ColumnWrapValue, Contain,
    ContainIntrinsicSize, ContainerType, ContentAlignmentValue, ContentComponent, ContentList,
    CornerShape, CounterResetValue, CssColor, CssPosition, CssPositionOffset, Direction,
    DisplayValue, EmptyCellsValue, FilterFunction, FlexBasisValue, FlexDirectionValue,
    FlexWrapValue, FloatValue, FontFamilyName, FontFeatureSettings, FontKerning,
    FontLanguageOverride, FontOpticalSizing, FontPaletteValue, FontStyle, FontSynthesisValue,
    FontVariantCaps, FontVariantEastAsian, FontVariantEmoji, FontVariantLigatures,
    FontVariantNumeric, FontVariantPosition, FontVariationSettings, GridAutoFlowValue,
    GridLineValue, GridTemplateAreasValue, GridTemplateTracks, GridTrackSize, HangingPunctuation,
    HyphenateCharacter, HyphenateLimitChars, Hyphens, ImageRendering, Isolation, Length,
    LengthOrAuto, LengthOrNormal, LengthPercentageOrCalc, LetterSpacingValue, LineBreak, LineClamp,
    LineHeight, ListStylePosition, ListStyleType, MaskBox, MaskComposite, MaskImage, MaskMode,
    MixBlendMode, ObjectFit, OffsetAnchor, OffsetPath, OffsetPosition, OffsetRotate, Outline,
    OutlineColor, OutlineStyle, OverflowValue, OverflowWrap, OverflowXY, PageValue, PositionValue,
    RelativeCalcLengthPercentage, RelativeCalcUnit, RubyPosition, SelfAlignmentValue, ShapeOutside,
    Sides, TabSize, TableLayoutValue, TextAlign, TextAlignLast, TextAutospace, TextBoxEdge,
    TextBoxTrim, TextCombineUpright, TextDecorationColor, TextDecorationInset, TextDecorationLine,
    TextDecorationSkipInk, TextDecorationSkipSpaces, TextDecorationStyle, TextDecorationThickness,
    TextEmphasisHEdge, TextEmphasisPosition, TextEmphasisShape, TextEmphasisStyle,
    TextEmphasisVEdge, TextGroupAlign, TextIndentLength, TextJustify, TextOrientation,
    TextOverflowValue, TextShadowItem, TextSpacingTrim, TextTransform, TextUnderlineOffset,
    TextUnderlinePosition, TextWrapMode, TextWrapStyle, TransformBox, TransformFunction,
    UnicodeBidi, VerticalAlign, Visibility, VisualBox, WebkitBoxOrient, WhiteSpace,
    WhiteSpaceCollapse, WillChange, WordBreak, WordSpaceTransform, WordSpacingValue, WritingMode,
    ZIndexValue, empty_box_shadow_list, empty_content_list, empty_counter_entries,
    empty_counter_reset_entries, empty_filter_list, empty_quotes_entries, empty_string_set_entries,
    empty_text_shadow_list, empty_transform_list, initial_font_family,
    initial_grid_auto_track_list, resolve_display_for_float, resolve_overflow,
    resolve_text_align_internal_center, resolve_text_align_match_parent, resolve_writing_mode,
};
use crate::resolve::{
    ComputedBoxShadowItem, ComputedCssPosition, ComputedLength, ComputedLengthPercentageOrAuto,
    ComputedLineHeight, ComputedOffsetAnchor, ComputedOffsetPosition, ComputedTextIndent,
    ComputedTransformFunction, NormalLineHeight, ResolveContext, empty_computed_box_shadow_list,
    empty_computed_text_shadow_list, lift_border_spacing, lift_font_size, lift_letter_spacing,
    lift_line_height, lift_tab_size, lift_text_indent, lift_text_underline_offset,
    lift_word_spacing, resolve_background_image, resolve_background_size, resolve_border_radius,
    resolve_border_spacing, resolve_border_with_width_provenance, resolve_box_shadow_item,
    resolve_column_width, resolve_contain_intrinsic_size, resolve_css_position,
    resolve_css_position_offset, resolve_flex_basis, resolve_font_size, resolve_font_size_calc,
    resolve_grid_auto_track_list, resolve_grid_template_tracks, resolve_length,
    resolve_length_percentage, resolve_length_percentage_or_auto,
    resolve_length_percentage_or_calc, resolve_length_percentage_or_normal, resolve_letter_spacing,
    resolve_line_height, resolve_margin_length_or_auto,
    resolve_non_negative_length_percentage_or_calc, resolve_outline,
    resolve_size_length_percentage_or_auto, resolve_tab_size, resolve_text_decoration_inset,
    resolve_text_decoration_thickness, resolve_text_indent_calc_with_context,
    resolve_text_shadow_item, resolve_text_underline_offset, resolve_transform_function,
    resolve_vertical_align, resolve_word_spacing, used_line_height_length_or,
};

/// The `text-shadow` of a node's [`SpecifiedValues`].
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub enum SpecifiedTextShadow {
    /// A declared list, whose lengths phase 3 absolutizes.
    Specified(Arc<Vec<TextShadowItem>>),
    /// The parent's computed list, inherited as it is.
    Inherited(Arc<Vec<crate::resolve::ComputedTextShadow>>),
}

/// Per-node values after applying cascade winners but before absolutization.
///
/// Has the same set of fields as [`ComputedValues`], but **only fields carrying
/// lengths** retain specified-value types ([`Length`] / [`LengthOrAuto`] /
/// [`LineHeight`] / [`Border`]).
///
/// # Property-to-layer mapping
///
/// Different properties reach different resolution layers during Raikiri's
/// cascade. The field types below encode that mapping; the whole struct cannot
/// simply be called a collection of specified values:
///
/// | Layer | Fields |
/// | --- | --- |
/// | **Still specified** (awaiting phase 2 or phase 3 absolutization) | `font_size` / `line_height` / `padding` / `margin` / `border` / `border_radius` / `box_shadow` / `outline` / `width` / `height` / `text_indent` / `text_decoration_inset` / `text_decoration_thickness` / `letter_spacing` / `word_spacing` / `tab_size` / `text_shadow` / `background_size` / `background_position` / `object_position` / `border_spacing` |
/// | **Already computed-equivalent** (no lengths to absolutize) | `color` / `background_color` / `font_family` / `font_weight` / `display` / `list_style_type` / `list_style_position` / `counter_*` / `content` / `string_set` / `running_templates` / `text_align` / `direction` / `box_sizing` / `overflow` / `text_decoration_line` / `text_decoration_style` / `text_decoration_color` / `text_underline_position` / `text_emphasis_position` / `text_emphasis_style` / `text_emphasis_color` / `font_style` / `font_kerning` / `font_optical_sizing` / `font_variant_emoji` / `font_language_override` / `font_variant_ligatures` / `font_synthesis` / `font_variant_position` / `font_palette` / `font_variant_numeric` / `font_variant_east_asian` / `font_variant_caps` / `text_transform` / `text_combine_upright` / `text_orientation` / `unicode_bidi` / `visibility` / `z_index` / `word_break` / `overflow_wrap` / `break_before` / `break_after` / `break_inside` / `float` / `clear` / `white_space` / `white_space_collapse` / `hyphens` / `hyphenate_character` / `hyphenate_limit_chars` / `quotes` / `orphans` / `widows` / `background_repeat` / `background_attachment` / `background_clip` / `background_origin` / `background_image`\* / `object_fit` / `table_layout` / `border_collapse` / `caption_side` / `empty_cells` |
/// | **Variant-dependent layer** (the type is the same in both layers, but some variants require absolutization) | `vertical_align` — see [`Self::vertical_align`] |
///
/// \* For `background_image`, the `None` and `Url(String)` variants fit the
/// computed-equivalent classification. The `Gradient(..)` variant (CSS Images 4
/// §3) also contains `<length-percentage>` and `<angle>`, yet remains classified
/// here as computed-equivalent. Unlike the `vertical_align` variants, which
/// **are resolved** in phase 2/3, gradient lengths and angles **are never
/// absolutized in these phases**: doing so requires the gradient box's own
/// dimensions, which are outside this struct's scope. See the field docs for
/// [`Self::background_image`].
///
/// The position of `font_weight` in the second row matters: `bolder` and
/// `lighter` are resolved against the parent's computed weight **when**
/// [`crate::cascade::apply_value`] **writes to this struct**. Thus the value
/// is held as a numeric weight (see "D5 invariant" below).
///
/// `font_size` remains in the specified layer, but `larger` and `smaller`
/// (`<relative-size>`) use that same D5 invariant: **at write time**, they are
/// resolved to an absolute value relative to the parent. The resulting
/// `Length::Px` is indistinguishable from an ordinary author-specified px
/// length at the type level, so its classification stays unchanged. See the
/// "D5 invariant" section below and the `FontSizeRelative` arm of
/// [`crate::cascade::apply_value`].
///
/// The page path has no equivalent staging struct. Instead,
/// [`crate::page::cascade_page`] runs the same two phases directly over a bag
/// of `PropertyValue`s. Its intermediate state stays local to that function
/// and is not public. Phase 3 in both paths uses the same functions in
/// [`crate::resolve`].
///
/// # D5 invariant — seed inherited fields from the **parent's computed values**
///
/// [`Self::inherit_from`] seeds inherited properties from the parent's
/// [`ComputedValues`]. This is **required for correctness**, not just an
/// optimization: the `PropertyValue::FontWeight` arm of
/// [`crate::cascade::apply_value`] resolves `bolder` and `lighter` relative
/// to the parent's computed font weight. Seeding from [`Self::initial`]
/// would lose that reference.
///
/// `font_size` follows the same rule: [`Self::inherit_from`] seeds it from
/// the parent's computed value through [`crate::resolve::lift_font_size`],
/// while the root uses the initial value.
///
/// # `text_align: match-parent` differs from D5
///
/// Like `bolder` and `lighter`, `text-align: match-parent` needs information
/// from the parent, but it **does not** use D5's read-before-write pattern.
/// D5 is safe because the `FontWeight` arm of `apply_value` reads and writes
/// only its own field (`self.font_weight`). Resolving `match-parent` requires
/// the parent's value of **another property (`direction`)**. Reusing that
/// trick would introduce a race: if this node has a `direction` winner, its
/// application order could cause the code to read the node's **own** direction
/// rather than its parent's. That would violate the application-order
/// independence invariant of [`crate::cascade::walk_from`]. Thus
/// `text_align`, like the D5 fields, is simply copied from the parent here
/// (see [`Self::inherit_from`]). After **all** winners have been applied,
/// [`Self::finalize`] / [`Self::finalize_as_root`] resolve `match-parent` using
/// an explicit reference to the parent's [`ComputedValues`] (see the docs for
/// [`crate::property::resolve_text_align_match_parent`]).
///
/// # `#[non_exhaustive]`
///
/// As with [`ComputedValues`], this makes future property additions source-compatible.
/// External callers should construct values via [`Self::initial`] or [`Self::inherit_from`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct SpecifiedValues {
    /// Staging value for [`ComputedValues::color`]; computed-equivalent.
    pub color: CssColor,
    /// Staging value for [`ComputedValues::color_modern`]; computed-equivalent.
    pub color_modern: bool,
    /// Staging value for [`ComputedValues::background_color`]; computed-equivalent.
    pub background_color: CssColor,
    /// Symbolic background color retained for explicit inheritance.
    pub(crate) background_color_expression: Option<SmolStr>,
    /// Border, outline, column-rule and text-decoration colors whose winning
    /// value refers to `currentcolor` inside a color function. Phase 3
    /// resolves them against this element's final `color`. These properties
    /// are not inherited, so a node starts with none.
    pub(crate) contextual_colors: Vec<crate::property::ContextualColor>,
    /// Staging value for [`ComputedValues::font_family`]; computed-equivalent.
    pub font_family: Arc<Vec<FontFamilyName>>,
    /// **Specified** `font-size`; phase 2 (`resolve_font_size`) absolutizes it
    /// against the **parent's** computed font size. Ignored while
    /// [`Self::font_size_calc`] is set.
    pub font_size: Length,
    /// A declared mixed-unit `font-size: calc()`, which phase 2 resolves in
    /// place of [`Self::font_size`]. Like [`Self::font_size_keyword_declared`],
    /// [`crate::cascade::apply_value`] clears it whenever another `font-size`
    /// value wins.
    pub(crate) font_size_calc: Option<RelativeCalcLengthPercentage>,
    /// Staging value for [`ComputedValues::font_size_keyword`]. Seeded from
    /// the parent's computed value and updated by
    /// [`crate::cascade::apply_value`]; see
    /// [`crate::computed::FontSizeKeywordInfo`].
    pub(crate) font_size_keyword: Option<FontSizeKeywordInfo>,
    /// Whether this node declares an `<absolute-size>` keyword itself.
    /// Phase 2 then computes the size from [`Self::font_size_keyword`] and
    /// this node's own `font_family` rather than from [`Self::font_size`],
    /// which only holds a 16px-`medium` placeholder.
    pub(crate) font_size_keyword_declared: bool,
    /// Staging value for [`ComputedValues::font_weight`]; **already
    /// computed-equivalent** (see the D5 invariant above). The `f32` type
    /// replaces `u16` to retain fractional weights.
    pub font_weight: f32,
    /// **Specified** `line-height`; phase 3 (`resolve_line_height`)
    /// absolutizes it against this node's computed font size.
    pub line_height: LineHeight,
    /// Staging value for [`ComputedValues::display`]; computed-equivalent.
    pub display: DisplayValue,
    /// Staging value for [`ComputedValues::list_style_type`]; inherited.
    pub list_style_type: ListStyleType,
    /// Staging value for [`ComputedValues::list_style_position`]; inherited.
    pub list_style_position: ListStylePosition,
    /// Staging value for [`ComputedValues::list_style_image`]; inherited.
    pub list_style_image: BackgroundImage,
    /// Staging value for [`ComputedValues::counter_reset`]; computed-equivalent.
    pub counter_reset: Arc<Vec<(SmolStr, CounterResetValue)>>,
    /// Staging value for [`ComputedValues::counter_increment`]; computed-equivalent.
    pub counter_increment: Arc<Vec<(SmolStr, i32)>>,
    /// Staging value for [`ComputedValues::counter_set`]; computed-equivalent.
    pub counter_set: Arc<Vec<(SmolStr, i32)>>,
    /// Staging value for [`ComputedValues::content`]; computed-equivalent.
    pub content: Arc<ContentList>,
    /// Staging value for [`ComputedValues::string_set`]; computed-equivalent.
    pub string_set: Arc<Vec<(SmolStr, Vec<ContentComponent>)>>,
    /// Staging value for [`ComputedValues::running_templates`]; computed-equivalent.
    pub running_templates: Vec<RunningTemplate>,
    /// Staging value for `position`; retains its keyword separately from
    /// running_templates to detect relative positioning.
    pub position: PositionValue,
    /// Staging value for [`ComputedValues::text_align`]; computed-equivalent.
    /// `match-parent` is **not resolved here**. See "`text_align: match-parent`
    /// differs from D5" in the docs for `Self`.
    pub text_align: TextAlign,
    /// [`ComputedValues::hanging_punctuation`] staging. The inherited keyword
    /// set is preserved for the line-layout consumer.
    pub hanging_punctuation: HangingPunctuation,
    /// Staging value for
    /// [`ComputedValues::text_autospace`](crate::computed::ComputedValues::text_autospace);
    /// its keyword/flag set is computed-equivalent and inherited.
    pub text_autospace: TextAutospace,
    /// Staging value for
    /// [`ComputedValues::word_space_transform`](crate::computed::ComputedValues::word_space_transform);
    /// inherited, initially `none`, and retained as specified.
    pub word_space_transform: WordSpaceTransform,
    /// Staging value for
    /// [`ComputedValues::text_spacing_trim`](crate::computed::ComputedValues::text_spacing_trim);
    /// inherited; its computed value is the specified keyword.
    pub text_spacing_trim: TextSpacingTrim,
    /// Staging value for
    /// [`ComputedValues::text_justify`](crate::computed::ComputedValues::text_justify);
    /// inherited and computed-equivalent because it is a keyword.
    pub text_justify: TextJustify,
    /// Staging value for
    /// [`ComputedValues::text_align_last`](crate::computed::ComputedValues::text_align_last);
    /// inherited and computed-equivalent because it is a keyword.
    pub text_align_last: TextAlignLast,
    /// Staging value for [`ComputedValues::direction`]; computed-equivalent.
    pub direction: Direction,
    /// Staging value for [`ComputedValues::writing_mode`]; **not yet
    /// computed-equivalent**. This field retains all five keywords exactly as
    /// specified. [`Self::absolutize_with`] normalizes `vertical-rl`,
    /// `vertical-lr`, `sideways-rl`, and `sideways-lr` to
    /// [`WritingMode::HorizontalTb`] via [`resolve_writing_mode`]. As with
    /// `text-align: match-parent`, resolution belongs to `finalize` /
    /// `absolutize_with`, not to staging (see the Non-goal section of the
    /// [`WritingMode`] docs and the `Self` docs).
    pub writing_mode: WritingMode,
    /// `ruby-position` — inherited annotation placement.
    pub ruby_position: RubyPosition,
    /// `text-indent`'s specified `<length-percentage>`, including a deferred
    /// linear `calc()`. Phase 3 resolves its `em` term against this element's
    /// computed font size; percentages remain unresolved. This property is
    /// inherited, so [`Self::inherit_from`] lifts the parent's computed value
    /// into the staging type. CSS Text 3 §8.1
    /// <https://www.w3.org/TR/css-text-3/#text-indent-property>.
    pub text_indent: TextIndentLength,
    /// `text-indent`'s `hanging` flag staging. Inherited, initial `false`.
    pub text_indent_hanging: bool,
    /// `text-indent`'s `each-line` flag staging. Inherited, initial `false`.
    pub text_indent_each_line: bool,
    /// **Specified** `padding`; phase 3 (`resolve_padding`) absolutizes lengths
    /// but leaves percentages, and calc() sums or comparisons that contain one,
    /// unchanged.
    pub padding: Sides<crate::property::PaddingValue>,
    /// **Specified** `margin`; phase 3 (`resolve_margin_length_or_auto`) absolutizes its lengths.
    pub margin: Sides<LengthOrAuto>,
    /// **Specified** `border`; phase 3 (`resolve_border`) absolutizes its width and applies
    /// style gating for `none` and `hidden`.
    pub border: Sides<Border>,
    /// Whether each border and column-rule width was lifted from a computed value.
    /// Such widths must keep their exact value through phase 3 instead of being snapped again.
    pub(crate) border_width_is_computed: [bool; 5],
    /// **Specified** `border-radius`; phase 3 absolutizes all corner lengths against this node's
    /// font size and line height.
    pub border_radius: BorderRadius,
    /// **Specified** `box-shadow`; phase 3 absolutizes each shadow's lengths. This property is
    /// not inherited.
    pub box_shadow: Arc<Vec<BoxShadowItem>>,
    /// **Specified** `outline`; phase 3 absolutizes its width and sets the computed width to zero
    /// for `outline-style: none`.
    pub outline: Outline,
    /// **Specified** `outline-offset`; phase 3 absolutizes it (CSS UI 3 §4.5
    /// <https://www.w3.org/TR/css-ui-3/#outline-offset>). It is a non-inherited `<length>` with
    /// initial value `0`; negatives are allowed.
    pub outline_offset: Length,
    /// **Specified** `overflow-clip-margin`; phase 3 absolutizes its length
    /// (CSS Overflow 4 §3.2). Non-inherited, initial `0px`.
    pub overflow_clip_margin: crate::property::OverflowClipMargin,
    /// **Specified** `width`; absolutized in phase 3.
    pub width: LengthOrAuto,
    /// **Specified** `height`; absolutized in phase 3.
    pub height: LengthOrAuto,
    /// **Specified** `max-width`; absolutized in phase 3.
    pub max_width: LengthOrAuto,
    /// **Specified** `max-height`; absolutized in phase 3.
    pub max_height: LengthOrAuto,
    /// **Specified** `min-width`; absolutized in phase 3.
    pub min_width: LengthOrAuto,
    /// **Specified** `min-height`; absolutized in phase 3.
    pub min_height: LengthOrAuto,
    /// **Specified** `min-block-size`; phase 3 absolutizes it and maps it onto physical
    /// min-width/min-height according to `writing-mode`.
    pub min_block_size: Option<LengthOrAuto>,
    /// **Specified** `min-inline-size`; phase 3 maps it onto physical min-width/min-height
    /// according to `writing-mode`, then absolutizes it.
    pub min_inline_size: Option<LengthOrAuto>,
    /// **Specified** `max-inline-size`; phase 3 maps it onto physical max-width/max-height
    /// according to `writing-mode`, then absolutizes it.
    pub max_inline_size: Option<LengthOrAuto>,
    /// **Specified** `max-block-size`; phase 3 maps it onto physical max-height/max-width
    /// according to `writing-mode`, then absolutizes it.
    pub max_block_size: Option<LengthOrAuto>,
    /// **Specified** `inline-size`; phase 3 maps it onto physical `width` or
    /// `height` according to `writing-mode`, then absolutizes it.
    pub inline_size: Option<LengthOrAuto>,
    /// **Specified** `block-size`; mapped onto the axis perpendicular to
    /// [`Self::inline_size`] in phase 3.
    pub block_size: Option<LengthOrAuto>,
    /// Whether `height` and `block-size` keep the sizing keywords `min-content`,
    /// `max-content` and `fit-content`. An element sizes itself to its content along the block
    /// axis for all of them (CSS Sizing 3 §5.1), so they compute to `auto` unless the box is one
    /// that fills the space it is given for `auto`, as a page-margin box does.
    pub(crate) keeps_block_size_keywords: bool,
    /// The keyword that the `height` that wins, or the `block-size` that maps onto it, was
    /// declared with, if it computed to `auto` for want of [`Self::keeps_block_size_keywords`].
    /// Set in phase 3; see [`ComputedValues::height_keyword`].
    pub(crate) height_keyword: Option<ContentSizeKeyword>,
    /// Cascade precedence of the winning size declarations (`width`,
    /// `height`, `inline-size`, `block-size` and the minimum and maximum
    /// sizes). Phase 3 lets the logical and physical declaration that map onto
    /// the same axis compete in cascade order.
    pub(crate) size_precedence: SizePrecedence,
    /// **Specified** `top`; absolutized in phase 3.
    pub top: LengthOrAuto,
    /// **Specified** `right`; absolutized in phase 3.
    pub right: LengthOrAuto,
    /// **Specified** `bottom`; absolutized in phase 3.
    pub bottom: LengthOrAuto,
    /// **Specified** `left`; absolutized in phase 3.
    pub left: LengthOrAuto,
    /// Staging value for [`ComputedValues::box_sizing`]; computed-equivalent.
    pub box_sizing: BoxSizing,
    /// Staging value for [`ComputedValues::overflow`]. `OverflowValue` has no lengths, so the
    /// layer is computed-equivalent, but cross-axis computed-value coupling is **not resolved
    /// here**. For the same reason as "`text_align: match-parent` differs from D5" in the
    /// `Self` docs, phase 3 ([`Self::absolutize_with`]) calls [`resolve_overflow`].
    pub overflow: OverflowXY,
    /// Staging value for [`ComputedValues::text_decoration_line`]; computed-equivalent because
    /// `TextDecorationLine` has no lengths.
    pub text_decoration_line: TextDecorationLine,
    /// Staging value for [`ComputedValues::text_decoration_style`]; computed-equivalent because
    /// `TextDecorationStyle` has no lengths.
    pub text_decoration_style: TextDecorationStyle,
    /// Staging value for [`ComputedValues::text_decoration_color`]; computed-equivalent because
    /// `TextDecorationColor` has no lengths. Resolving currentcolor at used-value time belongs to
    /// painting.
    pub text_decoration_color: TextDecorationColor,
    /// Staging value for [`ComputedValues::text_decoration_thickness`]; phase 3 absolutizes
    /// `<length>` against this node's font size / line height.
    pub text_decoration_thickness: TextDecorationThickness,
    /// Staging value for [`ComputedValues::text_decoration_skip_ink`]; inherited, keyword-only,
    /// and computed-equivalent.
    pub text_decoration_skip_ink: TextDecorationSkipInk,
    /// Staging value for [`ComputedValues::text_decoration_skip_spaces`]; inherited,
    /// keyword-set-only, and computed-equivalent.
    pub text_decoration_skip_spaces: TextDecorationSkipSpaces,
    /// Staging value for [`ComputedValues::text_decoration_inset`]; phase 3 absolutizes lengths
    /// such as `em`/`rem` against this node's font size and line height.
    pub text_decoration_inset: TextDecorationInset,
    /// Staging value for [`ComputedValues::text_underline_offset`]; phase 3 absolutizes inherited
    /// lengths against the declaring node's font size, while percentages remain relative in the
    /// computed value.
    pub text_underline_offset: TextUnderlineOffset,
    /// [`ComputedValues::text_underline_position`] staging. Inherited keyword
    /// set; no relative-value resolution is required.
    pub text_underline_position: TextUnderlinePosition,
    /// [`ComputedValues::text_emphasis_position`] staging. Inherited keyword
    /// value; no relative-value resolution is required.
    pub text_emphasis_position: TextEmphasisPosition,
    /// [`ComputedValues::text_emphasis_style`] staging. Inherited shape/fill
    /// or string value; no relative-value resolution is required.
    pub text_emphasis_style: TextEmphasisStyle,
    /// [`ComputedValues::text_emphasis_color`] staging. Inherited `currentColor`
    /// or resolved color value; no relative-value resolution is required.
    pub text_emphasis_color: TextDecorationColor,
    /// Staging value for [`ComputedValues::vertical_align`]. Its type is the same
    /// [`VerticalAlign`] as [`ComputedValues::vertical_align`], but its resolution layer depends
    /// on the variant. The six keywords `baseline`, `sub`, `super`, `middle`, `text-top`, and
    /// `text-bottom` are computed-equivalent (no lengths); [`VerticalAlign::Length`] and
    /// [`VerticalAlign::Calc`] remain specified and retain `em`/`rem` or mixed px/% until
    /// [`Self::absolutize_with`] calls `resolve_vertical_align`. See that
    /// function's docs for why the types are not split.
    pub vertical_align: VerticalAlign,
    /// Staging value for [`ComputedValues::font_style`]; computed-equivalent because `FontStyle`
    /// carries no lengths within this crate's scope.
    pub font_style: FontStyle,
    /// [`ComputedValues::font_kerning`] staging; inherited keyword, computed-equivalent.
    pub font_kerning: FontKerning,
    /// [`ComputedValues::font_optical_sizing`] staging; inherited keyword, computed-equivalent.
    pub font_optical_sizing: FontOpticalSizing,
    /// [`ComputedValues::font_variant_emoji`] staging; inherited keyword, computed-equivalent.
    pub font_variant_emoji: FontVariantEmoji,
    /// [`ComputedValues::font_language_override`] staging; inherited keyword/string, computed-equivalent.
    pub font_language_override: FontLanguageOverride,
    /// [`ComputedValues::font_variant_ligatures`] staging; inherited keyword, computed-equivalent.
    pub font_variant_ligatures: FontVariantLigatures,
    /// [`ComputedValues::font_synthesis`] staging; inherited computed keyword set.
    pub font_synthesis: FontSynthesisValue,
    /// [`ComputedValues::font_variant_position`] staging; inherited computed keyword.
    pub font_variant_position: FontVariantPosition,
    /// [`ComputedValues::font_palette`] staging; inherited computed keyword or identifier.
    pub font_palette: FontPaletteValue,
    /// [`ComputedValues::font_variant_numeric`] staging; inherited computed keyword set.
    pub font_variant_numeric: FontVariantNumeric,
    /// [`ComputedValues::font_variant_east_asian`] staging; inherited computed value.
    pub font_variant_east_asian: FontVariantEastAsian,
    /// Specified sequence; preserves authored order and duplicates until finalization.
    /// Inherited values come from the parent computed value.
    pub font_variation_settings: FontVariationSettings,
    /// Specified OpenType features; inherited values come from the parent computed value.
    pub font_feature_settings: FontFeatureSettings,
    /// Staging value for [`ComputedValues::font_variant_caps`]; computed-equivalent because
    /// `FontVariantCaps` carries no lengths.
    pub font_variant_caps: FontVariantCaps,
    /// Staging value for [`ComputedValues::text_transform`]; computed-equivalent because
    /// `TextTransform` carries no lengths.
    pub text_transform: TextTransform,
    /// Staging value for [`ComputedValues::text_combine_upright`]; computed-equivalent because
    /// `TextCombineUpright` carries no lengths.
    pub text_combine_upright: TextCombineUpright,
    /// Staging value for [`ComputedValues::text_orientation`]; computed-equivalent because
    /// `TextOrientation` carries no lengths.
    pub text_orientation: TextOrientation,
    /// Staging value for [`ComputedValues::unicode_bidi`]; computed-equivalent because
    /// `UnicodeBidi` carries no lengths.
    pub unicode_bidi: UnicodeBidi,
    /// Staging value for [`ComputedValues::visibility`]; computed-equivalent because `Visibility`
    /// carries no lengths.
    pub visibility: Visibility,
    /// Staging value for [`ComputedValues::z_index`]; computed-equivalent because `ZIndexValue`
    /// carries no lengths.
    pub z_index: ZIndexValue,
    /// Staging value for [`ComputedValues::word_break`]; computed-equivalent because `WordBreak`
    /// carries no lengths.
    pub word_break: WordBreak,
    /// Staging value for [`ComputedValues::line_break`]; computed-equivalent.
    pub line_break: LineBreak,
    /// Staging value for [`ComputedValues::overflow_wrap`]; computed-equivalent because
    /// `OverflowWrap` carries no lengths. The legacy `word-wrap` alias also maps to this field
    /// (see the [`ComputedValues::overflow_wrap`] docs).
    pub overflow_wrap: OverflowWrap,
    /// **Specified** `letter-spacing`; phase 3 (`resolve_letter_spacing`)
    /// resolves it into a computed CSS value and a renderer-facing absolute fallback.
    pub letter_spacing: LetterSpacingValue,
    /// **Specified** `word-spacing`; its CSS Text 4 length-percentage grammar remains available
    /// through phase 3 for CSSOM computed-value exposure.
    pub word_spacing: WordSpacingValue,
    /// **Specified** `tab-size`; phase 3 (`resolve_tab_size`) absolutizes `<length>` against
    /// this node's computed font size. `<number>` needs no absolutization, as with
    /// [`Self::flex_grow`].
    pub tab_size: TabSize,
    /// Staging value for [`ComputedValues::break_before`]; computed-equivalent because
    /// `BreakBetween` carries no lengths.
    pub break_before: BreakBetween,
    /// Staging value for [`ComputedValues::break_after`]; computed-equivalent because
    /// `BreakBetween` carries no lengths.
    pub break_after: BreakBetween,
    /// Staging value for [`ComputedValues::break_inside`]; computed-equivalent because
    /// `BreakInside` carries no lengths.
    pub break_inside: BreakInside,
    /// `page` is non-inherited and selects the page type for the box that
    /// establishes the next class-A break point (CSS Paged Media 3 §8.1).
    pub page: PageValue,
    /// Staging value for [`ComputedValues::float`]; computed-equivalent because `FloatValue`
    /// carries no lengths.
    pub float: FloatValue,
    /// Staging value for [`ComputedValues::clear`]; computed-equivalent because `ClearValue`
    /// carries no lengths.
    pub clear: ClearValue,
    /// Staging value for [`ComputedValues::white_space`]; computed-equivalent because
    /// `WhiteSpace` carries no lengths.
    pub white_space: WhiteSpace,
    /// [`ComputedValues::white_space_collapse`] staging. Computed-equivalent:
    /// this keyword enum carries no lengths.
    pub white_space_collapse: WhiteSpaceCollapse,
    /// `text-wrap` wrapping component staging. Inherited, initial `wrap`.
    pub text_wrap: TextWrapMode,
    /// `text-wrap-style` staging. Inherited, initial `auto`.
    pub text_wrap_style: TextWrapStyle,
    /// `white-space-collapse` after shorthand expansion and per-longhand
    /// cascade selection. Inherited. The CSSOM does not
    /// read it; it serializes the declared fields above.
    pub effective_white_space_collapse: WhiteSpaceCollapse,
    /// `text-wrap-mode` after shorthand expansion and per-longhand cascade
    /// selection. Inherited. The CSSOM does not
    /// read it.
    pub effective_text_wrap_mode: TextWrapMode,
    /// Staging value for [`ComputedValues::hyphens`]; computed-equivalent because `Hyphens`
    /// carries no lengths.
    pub hyphens: Hyphens,
    /// Staging value for [`ComputedValues::hyphenate_character`]. Inherited string/keyword.
    pub hyphenate_character: HyphenateCharacter,
    /// Staging value for [`ComputedValues::hyphenate_limit_chars`]. Inherited computed triple.
    pub hyphenate_limit_chars: HyphenateLimitChars,
    /// Staging value for [`ComputedValues::flex_direction`]; computed-equivalent because
    /// `FlexDirectionValue` carries no lengths.
    pub flex_direction: FlexDirectionValue,
    /// Staging value for [`ComputedValues::flex_wrap`]; computed-equivalent because
    /// `FlexWrapValue` carries no lengths.
    pub flex_wrap: FlexWrapValue,
    /// Staging value for [`ComputedValues::flex_grow`]; computed-equivalent because `<number>`
    /// needs no absolutization (see the [`ComputedValues::flex_grow`] docs).
    pub flex_grow: f32,
    /// Staging value for [`ComputedValues::flex_shrink`]; computed-equivalent.
    pub flex_shrink: f32,
    /// **Specified** `flex-basis`; phase 3 (`resolve_flex_basis`) preserves `auto` and
    /// `content` but absolutizes `<length-percentage>`, as with [`Self::width`].
    pub flex_basis: FlexBasisValue,
    /// Staging value for [`ComputedValues::order`]; computed-equivalent because `<integer>` needs
    /// no absolutization, as with [`Self::flex_grow`].
    pub order: i32,
    /// Staging value for [`ComputedValues::justify_content`]; computed-equivalent because
    /// `ContentAlignmentValue` carries no lengths.
    pub justify_content: ContentAlignmentValue,
    /// Staging value for [`ComputedValues::align_content`]; computed-equivalent.
    pub align_content: ContentAlignmentValue,
    /// Staging value for [`ComputedValues::align_items`]; computed-equivalent because
    /// `SelfAlignmentValue` carries no lengths.
    pub align_items: SelfAlignmentValue,
    /// Staging value for [`ComputedValues::align_self`]; computed-equivalent.
    pub align_self: AlignSelfValue,
    /// **Specified** `row-gap`; phase 3 (`resolve_length_percentage_or_normal`) preserves
    /// `normal` and absolutizes `<length-percentage>`. Like [`Self::letter_spacing`], it remains
    /// in the specified layer, but its representation of computed `normal` differs (see
    /// [`crate::resolve::ComputedLengthPercentageOrNormal`]).
    pub row_gap: LengthOrNormal,
    /// **Specified** `column-gap`; absolutized in the same phase as [`Self::row_gap`].
    pub column_gap: LengthOrNormal,
    /// **Specified** `contain-intrinsic-width`; phase 3 absolutizes its length.
    pub contain_intrinsic_width: ContainIntrinsicSize,
    /// **Specified** `contain-intrinsic-height`; absolutized like
    /// [`Self::contain_intrinsic_width`].
    pub contain_intrinsic_height: ContainIntrinsicSize,
    /// Staging value for [`ComputedValues::quotes`]; computed-equivalent because it has no
    /// lengths to absolutize.
    pub quotes: Arc<Vec<(SmolStr, SmolStr)>>,
    /// Whether an empty quotes list is the initial `auto` value.
    pub quotes_auto: bool,
    /// `text-shadow`, which is **inherited** and a variable-length list. A
    /// declared list is [`SpecifiedTextShadow::Specified`], and phase 3
    /// (`resolve_text_shadow_item`) absolutizes three lengths in each item.
    /// `Self::inherit_from` seeds it with the parent's computed list as
    /// [`SpecifiedTextShadow::Inherited`], which phase 3 keeps as it is, so a
    /// node that declares none shares its parent's list. See the
    /// [`ComputedValues::text_shadow`] docs.
    pub text_shadow: SpecifiedTextShadow,
    /// **Specified** `grid-template-columns`; phase 3 absolutizes `<length-percentage>` in its
    /// track list but preserves `none`. This follows the "keyword or absolutize" pattern of
    /// [`Self::flex_basis`] across an entire track list instead of one value.
    pub grid_template_columns: GridTemplateTracks,
    /// **Specified** `grid-template-rows`; follows the same absolutization phase as
    /// [`Self::grid_template_columns`].
    pub grid_template_rows: GridTemplateTracks,
    /// Staging value for [`ComputedValues::grid_template_areas`]; computed-equivalent: the spec
    /// defines its computed value as the keyword `none` or a list of strings. Unlike track
    /// sizing, it has no `<length-percentage>` to absolutize (see [`GridTemplateAreasValue`]).
    pub grid_template_areas: GridTemplateAreasValue,
    /// **Specified** `grid-auto-columns`; phase 3 applies the same track-size absolutization as
    /// for [`Self::grid_template_columns`].
    pub grid_auto_columns: Arc<Vec<GridTrackSize>>,
    /// **Specified** `grid-auto-rows`; follows the same absolutization phase as
    /// [`Self::grid_auto_columns`].
    pub grid_auto_rows: Arc<Vec<GridTrackSize>>,
    /// Staging value for [`ComputedValues::grid_auto_flow`]; computed-equivalent because
    /// `GridAutoFlowValue` carries no lengths.
    pub grid_auto_flow: GridAutoFlowValue,
    /// Staging value for [`ComputedValues::grid_row_start`]; computed-equivalent because
    /// `GridLineValue` carries no lengths.
    pub grid_row_start: GridLineValue,
    /// Staging value for [`ComputedValues::grid_row_end`]; computed-equivalent.
    pub grid_row_end: GridLineValue,
    /// Staging value for [`ComputedValues::grid_column_start`]; computed-equivalent.
    pub grid_column_start: GridLineValue,
    /// Staging value for [`ComputedValues::grid_column_end`]; computed-equivalent.
    pub grid_column_end: GridLineValue,
    /// Staging value for [`ComputedValues::justify_items`]; computed-equivalent because
    /// `SelfAlignmentValue` carries no lengths.
    pub justify_items: SelfAlignmentValue,
    /// Staging value for [`ComputedValues::justify_self`]; computed-equivalent.
    pub justify_self: AlignSelfValue,
    /// Staging value for [`ComputedValues::orphans`]; computed-equivalent because `<integer>`
    /// carries no lengths.
    pub orphans: i32,
    /// Staging value for [`ComputedValues::widows`]; same layer as [`Self::orphans`].
    pub widows: i32,
    /// Specified `background-repeat` list, one item per layer; `None` is the
    /// initial single `repeat` layer. Computed-equivalent because
    /// `BackgroundRepeat` carries no lengths.
    pub background_repeat: Option<Arc<[BackgroundRepeat]>>,
    /// Specified `background-attachment` list; `None` is the initial single
    /// `scroll` layer. Computed-equivalent.
    pub background_attachment: Option<Arc<[BackgroundAttachment]>>,
    /// Specified `background-clip` list; `None` is the initial single
    /// `border-box` layer. Computed-equivalent.
    pub background_clip: Option<Arc<[VisualBox]>>,
    /// Specified `background-origin` list; `None` is the initial single
    /// `padding-box` layer. Computed-equivalent.
    pub background_origin: Option<Arc<[VisualBox]>>,
    /// Specified `background-blend-mode` list; `None` is the initial single
    /// `normal` layer. Computed-equivalent.
    pub background_blend_mode: Option<Arc<[MixBlendMode]>>,
    /// **Specified** `background-size` list; `None` is the initial single
    /// `auto` layer. Phase 3 absolutizes `<length-percentage>` on each axis,
    /// as for `width` / `height`.
    pub background_size: Option<Arc<[BackgroundSize]>>,
    /// **Specified** `background-position-x` list; `None` is the initial single
    /// `0%` layer. Phase 3 absolutizes `<length-percentage>` in each offset.
    pub background_position_x: Option<Arc<[CssPositionOffset]>>,
    /// **Specified** `background-position-y` list; the vertical counterpart
    /// of `background_position_x`.
    pub background_position_y: Option<Arc<[CssPositionOffset]>>,
    /// Specified `background-image` list, whose length is the number of
    /// background layers; `None` is the initial single `none` layer. `None`
    /// and `Url(String)` items are computed-equivalent. Phase 3 absolutizes
    /// the font-relative part of `<length-percentage>` in `Gradient(..)` (CSS
    /// Images 4 §3), including `GradientColorStop::position` and `hint`,
    /// `RadialSize::Circle` / `Ellipse`, and `CssPosition` in
    /// `RadialGradient` / `ConicGradient`. Percentages pass through because
    /// they need the gradient box dimensions at paint / used-value time (see
    /// the `resolve_background_image` docs). Angles always pass through.
    /// Phase 3 also reconciles the other per-layer lists to this length.
    pub background_image: Option<Arc<[BackgroundImage]>>,
    /// Staging value for [`ComputedBorderImage::source`]; gradients are
    /// absolutized in phase 3 like each item of [`Self::background_image`].
    pub border_image_source: BackgroundImage,
    /// Staging value for [`ComputedBorderImage::slice`]; computed-equivalent.
    pub border_image_slice: BorderImageSlice,
    /// **Specified** `border-image-width`; phase 3 absolutizes its lengths.
    pub border_image_width: Sides<BorderImageWidthSide<LengthPercentageOrCalc>>,
    /// **Specified** `border-image-outset`; phase 3 absolutizes its lengths.
    pub border_image_outset: Sides<BorderImageOutsetSide<Length>>,
    /// Staging value for [`ComputedBorderImage::repeat`]; computed-equivalent.
    pub border_image_repeat: BorderImageRepeat,
    /// Staging value for [`ComputedValues::object_fit`]; computed-equivalent because `ObjectFit`
    /// carries no lengths.
    pub object_fit: ObjectFit,
    /// Inherited scaling hint for raster images. Defaults to [`ImageRendering::Auto`].
    pub image_rendering: ImageRendering,
    /// **Specified** `object-position`; phase 3 absolutizes `<length-percentage>` in each offset,
    /// as for `background_position`, reusing the [`CssPosition`] type.
    pub object_position: CssPosition,
    /// **Specified** `opacity`; retains even out-of-range values without clamping (see "specified
    /// preserves, computed clamps" in the [`ComputedValues::opacity`] docs). Phase 3
    /// ([`Self::absolutize_with`]) clamps it.
    pub opacity: f32,
    /// **Specified** `isolation`; always a keyword. It passes through without absolutization, as
    /// with `object_fit`.
    pub isolation: Isolation,
    /// `box-decoration-break`. **non-inherited**, initial:
    /// [`BoxDecorationBreak::Slice`] (CSS Fragmentation 3 §5.4).
    pub box_decoration_break: BoxDecorationBreak,
    /// **Specified** `mix-blend-mode`; same pass-through shape as `isolation`.
    pub mix_blend_mode: MixBlendMode,
    /// **Specified** `contain`; same pass-through shape as `isolation`.
    pub contain: Contain,
    /// Non-inherited `container-type`, initially [`ContainerType::Normal`].
    pub container_type: ContainerType,
    /// **Specified** `will-change`; same pass-through shape as `isolation`.
    pub will_change: WillChange,
    /// **Specified** `mask-image`, one item per mask layer; `None` is the initial single
    /// `none` layer. As for `background_image`, phase 3 absolutizes font-relative parts of
    /// `<length-percentage>` in `Gradient(..)` but leaves percentages unchanged (see the
    /// `resolve_background_image` docs).
    pub mask_image: Option<Arc<[MaskImage]>>,
    /// **Specified** `mask-position`; `None` is its initial value, as for the other mask
    /// layer lists below.
    pub mask_position: Option<Arc<[CssPosition]>>,
    /// **Specified** `mask-size`.
    pub mask_size: Option<Arc<[BackgroundSize]>>,
    /// **Specified** `mask-repeat`.
    pub mask_repeat: Option<Arc<[BackgroundRepeat]>>,
    /// **Specified** `mask-origin`.
    pub mask_origin: Option<Arc<[MaskBox]>>,
    /// **Specified** `mask-clip`.
    pub mask_clip: Option<Arc<[MaskBox]>>,
    /// **Specified** `mask-composite`.
    pub mask_composite: Option<Arc<[MaskComposite]>>,
    /// **Specified** `mask-mode`.
    pub mask_mode: Option<Arc<[MaskMode]>>,
    /// **Specified** `clip-path`; has the same shape as `mask_image`. Embedded `<url>` values are
    /// not absolutized (see [`ClipPath`]).
    pub clip_path: ClipPath,
    /// **Specified** `border-shape`, as specified like `clip_path` (see
    /// [`BorderShape`]).
    pub border_shape: BorderShape,
    /// `initial-letter`, non-inherited, initial `normal` (CSS Inline 3 §7.2).
    pub initial_letter: crate::property::InitialLetter,
    /// **Specified** `transform`. CSS Transforms Level 1 §4 says its computed value is "as
    /// specified, but with lengths made absolute". Unlike `mask_image` / `filter` ("as
    /// specified", requiring no absolutization), phase 3 ([`Self::absolutize_with`]) absolutizes
    /// the non-percentage `Length` payload of `translate()`, `translateX()`, and `translateY()`
    /// against font size / root font size into `Px`. Percentages remain symbolic `Percent`, as
    /// with `resolve_length_percentage` (see
    /// [`crate::property::TransformFunction`]). `none` is represented by an empty list
    /// ([`empty_transform_list`]).
    pub transform: Arc<Vec<TransformFunction>>,
    /// **Specified** `translate`, `rotate` and `scale` (CSS Transforms Level 2 §5.1), each
    /// `None` for `none`. Phase 3 absolutizes the `translate` lengths as for `transform`.
    pub translate: Option<TransformFunction>,
    pub rotate: Option<TransformFunction>,
    pub scale: Option<TransformFunction>,
    /// Border-box origin, non-inherited, initial `50% 50%` (CSS Transforms 1 §5).
    pub transform_origin: CssPosition,
    /// Z origin; retained even though rendering currently supports only 2D.
    pub transform_origin_z: Length,
    /// `transform-box`, non-inherited, initial `view-box` (CSS Transforms 1 §6).
    pub transform_box: TransformBox,
    /// `shape-outside`, non-inherited, initial `none` (CSS Shapes 1 §4.1).
    pub shape_outside: ShapeOutside,
    /// `shape-margin`, non-inherited, initial `0` (CSS Shapes 1 §4.3).
    pub shape_margin: Length,
    /// `shape-image-threshold`, non-inherited, initial `0` (CSS Shapes 1
    /// §4.2).
    pub shape_image_threshold: f32,
    /// `corner-*-shape` of the top left, top right, bottom right and bottom
    /// left corners, non-inherited, initial `round` (CSS Borders 4 §5.1).
    pub corner_shape: [CornerShape; 4],
    /// `text-box-trim`, non-inherited, initial `none` (CSS Inline 3 §4.1).
    pub text_box_trim: TextBoxTrim,
    /// `text-box-edge`, inherited, initial `auto` (CSS Inline 3 §4.2).
    pub text_box_edge: TextBoxEdge,
    /// `offset-path`, non-inherited, initial `none` (CSS Motion Path 1 §2.1).
    pub offset_path: OffsetPath,
    /// `offset-distance`, non-inherited, initial `0` (CSS Motion Path 1 §2.3).
    pub offset_distance: LengthPercentageOrCalc,
    /// `offset-position`, non-inherited, initial `normal` (CSS Motion Path 1 §2.2).
    pub offset_position: OffsetPosition,
    /// `offset-anchor`, non-inherited, initial `auto` (CSS Motion Path 1 §2.5).
    pub offset_anchor: OffsetAnchor,
    /// `offset-rotate`, non-inherited, initial `auto` (CSS Motion Path 1 §2.4).
    pub offset_rotate: OffsetRotate,
    /// **Specified** `filter`; has the same list shape as `transform`, but embedded `Length`,
    /// `Angle`, and `f32` values are not absolutized (see [`FilterFunction`]). `none` is
    /// represented by an empty list ([`empty_filter_list`]).
    pub filter: Arc<Vec<FilterFunction>>,
    /// **Specified** `backdrop-filter`, in the shape of [`Self::filter`].
    pub backdrop_filter: Arc<Vec<FilterFunction>>,
    /// **Specified** `table-layout`; **non-inherited**, initially [`TableLayoutValue::Auto`] (CSS
    /// Tables 3 §4 <https://www.w3.org/TR/css-tables-3/#table-layout-property>). Because the
    /// computed value is the specified keyword, it passes through as staging for
    /// [`crate::computed::ComputedValues::table_layout`], in the same computed-equivalent
    /// category as [`Self::float`].
    pub table_layout: TableLayoutValue,
    /// **Specified** `text-overflow`; **non-inherited**, initially [`TextOverflowValue::Clip`]
    /// (CSS Overflow 3 §5.1). The computed value is the specified keyword, as for
    /// [`Self::table_layout`].
    pub text_overflow: TextOverflowValue,
    /// **Specified** `line-clamp`; **non-inherited**, initially [`LineClamp::None`]
    /// (CSS Overflow 4 §4.1). The computed value is the specified value.
    pub line_clamp: LineClamp,
    /// **Specified** `-webkit-box-orient`; **non-inherited**, initially
    /// [`WebkitBoxOrient::Horizontal`]. The computed value is the specified value.
    pub webkit_box_orient: WebkitBoxOrient,
    /// **Specified** gap decorations other than `column-rule-*`
    /// (CSS Gaps 1); **non-inherited**, initially [`GapRules::INITIAL`].
    pub gap_rules: crate::property::GapRules,
    /// **Specified** `border-collapse`; **inherited**, initially
    /// [`BorderCollapseValue::Separate`] (CSS Tables 3 §6
    /// <https://www.w3.org/TR/css-tables-3/#border-collapse-property>). Its computed value is the
    /// specified keyword, so staging for [`crate::computed::ComputedValues::border_collapse`]
    /// passes through unchanged. `Self::inherit_from` seeds it from the parent's computed value
    /// by a direct copy, as for [`Self::visibility`], not by lifting it like
    /// [`Self::text_indent`].
    pub border_collapse: BorderCollapseValue,
    /// **Specified** `border-spacing`; **inherited**, initially `0` (`0px` on both axes; CSS
    /// Tables 3 §6.1 <https://www.w3.org/TR/css-tables-3/#border-spacing-property>). Its computed
    /// value has two absolute lengths, so phase 3 absolutizes staging for
    /// [`crate::computed::ComputedValues::border_spacing`], as for the length-bearing arm of
    /// [`Self::tab_size`]. Since it is inherited, `Self::inherit_from` seeds it by lifting the
    /// parent's computed value with `lift_border_spacing`, again like the `Length` arm of
    /// [`Self::tab_size`].
    pub border_spacing: BorderSpacingValue,
    /// **Specified** `caption-side`; **inherited**, initially [`CaptionSideValue::Top`] (CSS
    /// Tables 3 §7 <https://www.w3.org/TR/css-tables-3/#caption-side-property>). The computed
    /// value is the specified keyword, so staging for
    /// [`crate::computed::ComputedValues::caption_side`] passes through unchanged.
    /// `Self::inherit_from` seeds it by directly copying the parent's computed value, with no
    /// lift needed for a keyword, as for [`Self::visibility`].
    pub caption_side: CaptionSideValue,
    /// **Specified** `empty-cells`; **inherited**, initially [`EmptyCellsValue::Show`] (CSS
    /// Tables 3 §8 <https://www.w3.org/TR/css-tables-3/#empty-cells-property>). The computed
    /// value is the specified keyword, so staging for
    /// [`crate::computed::ComputedValues::empty_cells`] passes through unchanged.
    /// `Self::inherit_from` seeds it by directly copying the parent's computed value, with no
    /// lift needed for a keyword, as for [`Self::visibility`].
    pub empty_cells: EmptyCellsValue,
    /// `column-count` specified value; non-inherited.
    pub column_count: ColumnCountValue,
    /// `column-fill` specified value; non-inherited, initial `balance`.
    pub column_fill: ColumnFillValue,
    /// `text-group-align` specified value; non-inherited, initial `none`.
    pub text_group_align: TextGroupAlign,
    /// Non-inherited `column-span`, initially `none`.
    pub column_span: ColumnSpanValue,
    /// `aspect-ratio` specified value; non-inherited, initial `auto`. It has
    /// no lengths, so it is computed-equivalent.
    pub aspect_ratio: AspectRatioValue,
    /// `column-width` specified value; non-inherited.
    pub column_width: ColumnWidthValue,
    /// `column-height` specified value; non-inherited, initial `auto`.
    pub column_height: ColumnWidthValue,
    /// `column-wrap` specified value; non-inherited, initial `auto`.
    pub column_wrap: ColumnWrapValue,
    /// Non-inherited column rule; resolves without contributing to box geometry.
    pub column_rule: Border,
    /// Whether the element is blockified whatever its `float`, as Chromium
    /// does an HTML `legend`: its `display` computes as a float's does (CSS
    /// 2.1 §9.7). Not inherited, and not a CSS property.
    pub(crate) blockified: bool,
    /// Whether an ancestor is a multicol container or inside one, copied from
    /// the parent's [`ComputedValues::multicol_flow`]. Not a CSS property.
    pub(crate) inside_multicol: bool,
    /// The parent's [`ComputedValues::horizontal_block_children`]. Not a CSS
    /// property.
    pub(crate) parent_horizontal_block_children: bool,
    /// The parent's [`ComputedValues::horizontal_children`]. Not a CSS
    /// property.
    pub(crate) parent_horizontal_children: bool,
    /// The parent's [`ComputedValues::ruby_writing_mode`]. Not a CSS
    /// property.
    pub(crate) parent_ruby_writing_mode: WritingMode,
}

/// Cascade sort key of a winning declaration: origin and importance rank,
/// element attachment and layer, specificity, source order, then position among the element's candidates
/// (CSS Cascading 4 §6.1).
pub(crate) type CascadePrecedence = (u8, (bool, u32), u32, u32, usize);

/// [`CascadePrecedence`] of each winning size declaration; `None` when no
/// declaration won for that property.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SizePrecedence {
    pub(crate) width: Option<CascadePrecedence>,
    pub(crate) height: Option<CascadePrecedence>,
    pub(crate) inline_size: Option<CascadePrecedence>,
    pub(crate) block_size: Option<CascadePrecedence>,
    pub(crate) min_width: Option<CascadePrecedence>,
    pub(crate) min_height: Option<CascadePrecedence>,
    pub(crate) max_width: Option<CascadePrecedence>,
    pub(crate) max_height: Option<CascadePrecedence>,
    pub(crate) min_block_size: Option<CascadePrecedence>,
    pub(crate) min_inline_size: Option<CascadePrecedence>,
    pub(crate) max_inline_size: Option<CascadePrecedence>,
    pub(crate) max_block_size: Option<CascadePrecedence>,
}

impl SizePrecedence {
    /// Record `rank` as the precedence of the winning declaration of `key`;
    /// a key that is not a size property is ignored.
    pub(crate) fn record(&mut self, key: crate::property::PropertyKey, rank: CascadePrecedence) {
        use crate::property::PropertyKey as K;
        let slot = match key {
            K::Width => &mut self.width,
            K::Height => &mut self.height,
            K::InlineSize => &mut self.inline_size,
            K::BlockSize => &mut self.block_size,
            K::MinWidth => &mut self.min_width,
            K::MinHeight => &mut self.min_height,
            K::MaxWidth => &mut self.max_width,
            K::MaxHeight => &mut self.max_height,
            K::MinBlockSize => &mut self.min_block_size,
            K::MinInlineSize => &mut self.min_inline_size,
            K::MaxInlineSize => &mut self.max_inline_size,
            K::MaxBlockSize => &mut self.max_block_size,
            _ => return,
        };
        *slot = Some(rank);
    }

    /// Record the declaration at `position` of a sequence that is already
    /// sorted in ascending cascade order, so its position stands for its
    /// precedence.
    pub(crate) fn record_in_order(&mut self, key: crate::property::PropertyKey, position: usize) {
        self.record(key, (0, (false, 0), 0, 0, position));
    }
}

/// Whether a logical size takes the place of the physical size on its axis,
/// which is the one declared later in cascade order.
///
/// CSS Logical Properties 1 §4: a logical property and the physical property
/// it maps to share one computed value. Without any recorded precedence, a
/// declared logical value wins.
fn logical_size_wins(
    physical_rank: Option<CascadePrecedence>,
    logical_declared: bool,
    logical_rank: Option<CascadePrecedence>,
) -> bool {
    if logical_rank.is_some() {
        logical_rank >= physical_rank
    } else {
        physical_rank.is_none() && logical_declared
    }
}

/// The value a logical size and the physical size on its axis share, see
/// [`logical_size_wins`]. A winner that was invalid at computed-value time
/// still takes its place in cascade order and computes to the initial `auto`.
fn pick_by_precedence<T>(
    physical: T,
    physical_rank: Option<CascadePrecedence>,
    logical: Option<T>,
    logical_rank: Option<CascadePrecedence>,
    initial: T,
) -> T {
    if logical_size_wins(physical_rank, logical.is_some(), logical_rank) {
        logical.unwrap_or(initial)
    } else {
        physical
    }
}

/// `size` as `auto` when it is one of the sizing keywords, which stand for the size of the
/// content.
fn without_sizing_keyword(size: LengthOrAuto) -> LengthOrAuto {
    match size {
        LengthOrAuto::MinContent
        | LengthOrAuto::MaxContent
        | LengthOrAuto::FitContent
        | LengthOrAuto::FitContentOf(_) => LengthOrAuto::Auto,
        other => other,
    }
}

/// The keyword `size` is, when it is `min-content`, `max-content` or `fit-content`, the
/// keywords a block size drops to `auto` because the content of a box has no size of its own
/// along that axis.
fn content_keyword(size: LengthOrAuto) -> Option<ContentSizeKeyword> {
    match size {
        LengthOrAuto::MinContent => Some(ContentSizeKeyword::MinContent),
        LengthOrAuto::MaxContent => Some(ContentSizeKeyword::MaxContent),
        LengthOrAuto::FitContent => Some(ContentSizeKeyword::FitContent),
        _ => None,
    }
}

impl SpecifiedValues {
    /// Inherit marker text with the UA defaults required by CSS Lists 3 §3.1.1.
    pub(crate) fn inherit_marker_from(parent: &ComputedValues) -> Self {
        let mut marker = Self::inherit_from(parent);
        marker.unicode_bidi = crate::property::UnicodeBidi::Isolate;
        marker.font_variant_numeric = FontVariantNumeric::initial();
        marker.font_variant_numeric.tabular_nums = true;
        marker.white_space = WhiteSpace::Pre;
        marker.white_space_collapse = WhiteSpaceCollapse::Preserve;
        marker.text_wrap = TextWrapMode::Nowrap;
        marker.effective_white_space_collapse = WhiteSpaceCollapse::Preserve;
        marker.effective_text_wrap_mode = TextWrapMode::Nowrap;
        marker.text_transform = TextTransform::None;
        marker
    }

    /// Staging values with the CSS-specified initial value for every property.
    ///
    /// The field-by-field comments of [`ComputedValues::initial`] and field
    /// docs of [`ComputedValues`] are the canonical sources for these initial
    /// values. This function provides their **specified representation**;
    /// absolutizing it produces [`ComputedValues::initial`] (checked by
    /// `initial_specified_finalizes_to_initial_computed`).
    ///
    /// Used to seed nodes with no parent (the document root or the start of
    /// a detached subtree).
    pub fn initial() -> Self {
        Self {
            color: CssColor::BLACK,
            color_modern: false,
            background_color: CssColor::TRANSPARENT,
            background_color_expression: None,
            contextual_colors: Vec::new(),
            // Shared Arc slot avoids an allocation per node (see the `initial_font_family` docs).
            font_family: initial_font_family(),
            // CSS Fonts 4 §2.5: the initial value is `medium` (16px here).
            font_size: Length::Px(crate::computed::INITIAL_FONT_SIZE_PX),
            font_size_calc: None,
            font_size_keyword: Some(FontSizeKeywordInfo::MEDIUM),
            font_size_keyword_declared: false,
            font_weight: 400.0,
            line_height: LineHeight::Normal,
            display: DisplayValue::Inline,
            list_style_type: ListStyleType::Disc,
            list_style_position: ListStylePosition::Outside,
            list_style_image: BackgroundImage::None,
            counter_reset: empty_counter_reset_entries(),
            counter_increment: empty_counter_entries(),
            counter_set: empty_counter_entries(),
            content: empty_content_list(),
            string_set: empty_string_set_entries(),
            running_templates: Vec::new(),
            position: PositionValue::Static,
            text_align: TextAlign::Start,
            // CSS Text 3 §8.2.1: hanging-punctuation initial is `none`.
            hanging_punctuation: HangingPunctuation::None,
            // CSS Text 4: text-autospace initial is `normal`.
            text_autospace: TextAutospace::Normal,
            // CSS Text 4: word-space-transform initial is `none`.
            word_space_transform: WordSpaceTransform::None,
            // CSS Text 4: text-spacing-trim initial is `normal`.
            text_spacing_trim: TextSpacingTrim::Normal,
            // CSS Text 3 §6.2: text-justify initial is `auto`.
            text_justify: TextJustify::Auto,
            // CSS Text 3 §6.1: text-align-last initial is `auto`.
            text_align_last: TextAlignLast::Auto,
            // CSS Writing Modes 4 §2.1: direction is initially `ltr`.
            direction: Direction::Ltr,
            // CSS Writing Modes 4 §3.2: writing-mode is initially `horizontal-tb`.
            writing_mode: WritingMode::HorizontalTb,
            ruby_position: RubyPosition::Over,
            // CSS Text 3 §8.1: text-indent is initially `0`.
            text_indent: TextIndentLength::Length(Length::Px(0.0)),
            text_indent_hanging: false,
            text_indent_each_line: false,
            padding: Sides::all(LengthPercentageOrCalc::Length(Length::Px(0.0)).into()),
            margin: Sides::all(LengthOrAuto::Length(Length::Px(0.0))),
            // CSS Backgrounds 3 §3.3 / §3.2 / §3.1: width=medium (3px) / style=none /
            // color=currentcolor. Style gating reduces the width to 0px in the computed layer
            // (`resolve_border`). These section numbers were corrected from 5.x using the spec's
            // actual `data-level` values. Keep 3.x throughout the crate: §5.x of Backgrounds 3
            // covers border-image, so do not restore 5.x here merely for "consistency".
            border: Sides::all(INITIAL_BORDER),
            border_width_is_computed: [false; 5],
            border_radius: BorderRadius {
                top_left: Length::Px(0.0).into(),
                top_right: Length::Px(0.0).into(),
                bottom_right: Length::Px(0.0).into(),
                bottom_left: Length::Px(0.0).into(),
            },
            box_shadow: empty_box_shadow_list(),
            outline: Outline {
                width: Length::Px(BORDER_WIDTH_MEDIUM_PX),
                style: OutlineStyle::None,
                color: OutlineColor::Invert,
            },
            // CSS UI 3 §4.5: outline-offset is initially `0`.
            outline_offset: Length::Px(0.0),
            overflow_clip_margin: crate::property::OverflowClipMargin::INITIAL,
            width: LengthOrAuto::Auto,
            height: LengthOrAuto::Auto,
            max_width: LengthOrAuto::Auto,
            max_height: LengthOrAuto::Auto,
            min_width: LengthOrAuto::Auto,
            min_height: LengthOrAuto::Auto,
            min_block_size: None,
            min_inline_size: None,
            max_inline_size: None,
            max_block_size: None,
            inline_size: None,
            size_precedence: SizePrecedence::default(),
            block_size: None,
            keeps_block_size_keywords: false,
            height_keyword: None,
            top: LengthOrAuto::Auto,
            right: LengthOrAuto::Auto,
            bottom: LengthOrAuto::Auto,
            left: LengthOrAuto::Auto,
            box_sizing: BoxSizing::ContentBox,
            // CSS Overflow 3 §3.1: overflow-x and overflow-y are initially `visible`.
            overflow: OverflowXY::both(OverflowValue::Visible),
            // CSS Text Decoration Module Level 3 §2.1/§2.2/§2.3: the respective initial values
            // are `none`, `solid`, and `currentcolor`.
            text_decoration_line: TextDecorationLine::NONE,
            text_decoration_style: TextDecorationStyle::Solid,
            text_decoration_color: TextDecorationColor::CurrentColor,
            text_decoration_thickness: TextDecorationThickness::Auto,
            // CSS Text Decoration 4: text-decoration-skip-ink initial is `auto`.
            text_decoration_skip_ink: TextDecorationSkipInk::Auto,
            // CSS Text Decoration 4: text-decoration-skip-spaces initial is `start end`.
            text_decoration_skip_spaces: TextDecorationSkipSpaces::StartEnd,
            // CSS Text Decoration 4 §2.9.1: initial is `0` and non-inherited.
            text_decoration_inset: TextDecorationInset::Lengths {
                start: Length::Px(0.0),
                end: Length::Px(0.0),
            },
            text_underline_offset: TextUnderlineOffset::Auto,
            text_underline_position: TextUnderlinePosition::AUTO,
            text_emphasis_position: TextEmphasisPosition::Position {
                vertical: TextEmphasisVEdge::Over,
                horizontal: Some(TextEmphasisHEdge::Right),
            },
            text_emphasis_style: TextEmphasisStyle::None,
            text_emphasis_color: TextDecorationColor::CurrentColor,
            // CSS 2.1 §10.8.1: vertical-align is initially `baseline`.
            vertical_align: VerticalAlign::Baseline,
            // CSS Fonts 4 §2.4: font-style is initially `normal`.
            font_style: FontStyle::Normal,
            font_kerning: FontKerning::Auto,
            // CSS Fonts 4 §8.1: font-optical-sizing initial is `auto`.
            font_optical_sizing: FontOpticalSizing::Auto,
            // CSS Fonts 4 §9.3: font-variant-emoji initial is `normal`.
            font_variant_emoji: FontVariantEmoji::Normal,
            // CSS Fonts 4 §6.13: font-language-override initial is `normal`.
            font_language_override: FontLanguageOverride::Normal,
            // CSS Fonts 4 §6.4: font-variant-ligatures initial is `normal`.
            font_variant_ligatures: FontVariantLigatures::Normal,
            font_synthesis: FontSynthesisValue::initial(),
            font_variant_position: FontVariantPosition::Normal,
            font_palette: FontPaletteValue::Normal,
            font_variant_numeric: FontVariantNumeric::initial(),
            font_variant_east_asian: FontVariantEastAsian::initial(),
            font_variation_settings: FontVariationSettings::Normal,
            font_feature_settings: FontFeatureSettings::Normal,
            // CSS Fonts Module Level 3 §6.6: font-variant-caps is initially `normal`.
            font_variant_caps: FontVariantCaps::Normal,
            // CSS Text Module Level 3 §2.1: text-transform is initially `none`.
            text_transform: TextTransform::None,
            // CSS Writing Modes 3 §9.1: text-combine-upright initial is `none`.
            text_combine_upright: TextCombineUpright::None,
            // CSS Writing Modes 3 §5.1: text-orientation initial is `mixed`.
            text_orientation: TextOrientation::Mixed,
            // CSS Writing Modes 3 §2.2: unicode-bidi initial is `normal`.
            unicode_bidi: UnicodeBidi::Normal,
            // CSS Display 3 §4: visibility is initially `visible`.
            visibility: Visibility::Visible,
            image_rendering: ImageRendering::Auto,
            // CSS2 §9.9.1: z-index is initially `auto`.
            z_index: ZIndexValue::Auto,
            // CSS Text 3 §5.1: word-break is initially `normal`.
            word_break: WordBreak::Normal,
            // CSS Text 3 §5.3: line-break is initially `auto`.
            line_break: LineBreak::Auto,
            // CSS Text 3 §5.4: overflow-wrap is initially `normal`.
            overflow_wrap: OverflowWrap::Normal,
            // CSS Text 3 §7.2 / §7.1: both letter-spacing and word-spacing are initially `normal`.
            letter_spacing: LetterSpacingValue::Normal,
            word_spacing: WordSpacingValue::Normal,
            // CSS Text Module Level 3 §4.2: tab-size is initially `8`.
            tab_size: TabSize::Number(8.0),
            // CSS Fragmentation Module Level 3 §3.1 / §3.2: break-before, break-after, and
            // break-inside are initially `auto`.
            break_before: BreakBetween::Auto,
            break_after: BreakBetween::Auto,
            break_inside: BreakInside::Auto,
            // CSS Paged Media 3 §8.1: page initial is `auto` and is not inherited.
            page: PageValue::Auto,
            // CSS2 §9.5.1 / §9.5.2: float and clear are both initially `none`.
            float: FloatValue::None,
            clear: ClearValue::None,
            // CSS Text 3 §3: white-space is initially `normal`.
            white_space: WhiteSpace::Normal,
            // CSS Text 4 white-space-collapse initial value is `collapse`.
            white_space_collapse: WhiteSpaceCollapse::Collapse,
            text_wrap: TextWrapMode::Wrap,
            text_wrap_style: TextWrapStyle::Auto,
            effective_white_space_collapse: WhiteSpaceCollapse::Collapse,
            effective_text_wrap_mode: TextWrapMode::Wrap,
            // CSS Text 3 §5.3: hyphens is initially `manual`.
            hyphens: Hyphens::Manual,
            // CSS Text 4: hyphenate-character initial is `auto`.
            hyphenate_character: HyphenateCharacter::Auto,
            // CSS Text 4: hyphenate-limit-chars initial is `auto`.
            hyphenate_limit_chars: HyphenateLimitChars::INITIAL,
            // CSS Flexible Box Layout Module Level 1 §5.1/§5.2: flex-direction is initially
            // `row`; flex-wrap is initially `nowrap`.
            flex_direction: FlexDirectionValue::Row,
            flex_wrap: FlexWrapValue::NoWrap,
            // CSS Flexible Box Layout Module Level 1 §7.2.1/§7.2.2: flex-grow is initially `0`;
            // flex-shrink is initially `1`.
            flex_grow: 0.0,
            flex_shrink: 1.0,
            // CSS Flexible Box Layout Module Level 1 §7.2.3: flex-basis is initially `auto`.
            flex_basis: FlexBasisValue::Auto,
            // CSS Flexible Box Layout Module Level 1 §4.2: order is initially `0`.
            order: 0,
            // CSS Box Alignment Module Level 3 §5.1 (justify-content / align-content) and §7.2
            // (align-items): the initial value is `normal`; for align-self (§6.2) it is `auto`.
            justify_content: ContentAlignmentValue::Normal,
            align_content: ContentAlignmentValue::Normal,
            align_items: SelfAlignmentValue::Normal,
            align_self: AlignSelfValue::Auto,
            // CSS Box Alignment Module Level 3 §8.1: row-gap and column-gap are initially `normal`.
            row_gap: LengthOrNormal::Normal,
            column_gap: LengthOrNormal::Normal,
            // CSS Box Sizing 4 §5: contain-intrinsic-width and -height are
            // initially `none`.
            contain_intrinsic_width: ContainIntrinsicSize::NONE,
            contain_intrinsic_height: ContainIntrinsicSize::NONE,
            // CSS Content 3 §2.4.1: the specified initial quotes value "depends on user agent".
            // Following the independent-implementation policy, we represent it as an empty list
            // (see the `ComputedValues::quotes` docs).
            quotes: empty_quotes_entries(),
            quotes_auto: true,
            // CSS Text Decoration Module Level 3 §4: text-shadow is initially `none`; use the
            // shared empty Arc slot (see the `empty_text_shadow_list` docs).
            text_shadow: SpecifiedTextShadow::Specified(empty_text_shadow_list()),
            // CSS Grid Layout Module Level 1 §7.2/§7.3: all grid-template-* properties are
            // initially `none`.
            grid_template_columns: GridTemplateTracks::None,
            grid_template_rows: GridTemplateTracks::None,
            grid_template_areas: GridTemplateAreasValue::None,
            // CSS Grid Layout Module Level 1 §7.6: grid-auto-columns and grid-auto-rows are
            // initially `auto`.
            grid_auto_columns: initial_grid_auto_track_list(),
            grid_auto_rows: initial_grid_auto_track_list(),
            // CSS Grid Layout Module Level 1 §7.7: grid-auto-flow is initially `row`.
            grid_auto_flow: GridAutoFlowValue::Row,
            // CSS Grid Layout Module Level 1 §8.3: grid-row-start/-end and grid-column-start/-end
            // are initially `auto`.
            grid_row_start: GridLineValue::Auto,
            grid_row_end: GridLineValue::Auto,
            grid_column_start: GridLineValue::Auto,
            grid_column_end: GridLineValue::Auto,
            // CSS Box Alignment Module Level 3 §7.1/§6.1: the initial justify-items /
            // justify-self values. See "legacy is unsupported" in the
            // `PropertyValue::JustifyItems` docs; justify-self is `auto`.
            justify_items: SelfAlignmentValue::Normal,
            justify_self: AlignSelfValue::Auto,
            // CSS Fragmentation Module Level 3 §3.3: orphans and widows are both initially `2`.
            orphans: 2,
            widows: 2,
            // CSS Backgrounds and Borders 3 §2.3-§2.9: `None` stands for each
            // per-layer longhand's initial single-layer list.
            background_repeat: None,
            background_attachment: None,
            background_clip: None,
            background_origin: None,
            background_blend_mode: None,
            background_size: None,
            background_position_x: None,
            background_position_y: None,
            background_image: None,
            border_image_source: BackgroundImage::None,
            border_image_slice: BorderImageSlice::INITIAL,
            border_image_width: BORDER_IMAGE_WIDTH_INITIAL,
            border_image_outset: BORDER_IMAGE_OUTSET_INITIAL,
            border_image_repeat: BorderImageRepeat::INITIAL,
            // CSS Images Module Level 3 §5.1: object-fit is initially `fill`.
            object_fit: ObjectFit::Fill,
            // CSS Images Module Level 3 §5.2: object-position is initially `50% 50%`, unlike
            // background-position (`0% 0%`).
            object_position: CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                vertical: CssPositionOffset::Start(Length::Percent(50.0)),
            },
            // CSS Color 4 §3.3: opacity is initially `1`.
            opacity: 1.0,
            // CSS Compositing and Blending Level 1 §3.4.2: isolation is initially `auto`.
            isolation: Isolation::Auto,
            box_decoration_break: BoxDecorationBreak::Slice,
            // CSS Compositing and Blending Level 1 §3.4.1: mix-blend-mode is initially `normal`.
            mix_blend_mode: MixBlendMode::Normal,
            // CSS Containment 2 §2: contain is initially `none`.
            contain: Contain::NONE,
            container_type: ContainerType::Normal,
            // CSS Will Change 1 §3: will-change is initially `auto`.
            will_change: WillChange::AUTO,
            // CSS Masking Level 1 §7: every mask layer list is at its initial value.
            mask_image: None,
            mask_position: None,
            mask_size: None,
            mask_repeat: None,
            mask_origin: None,
            mask_clip: None,
            mask_composite: None,
            mask_mode: None,
            // CSS Masking Level 1 §5.1: clip-path is initially `none`.
            clip_path: ClipPath::None,
            border_shape: BorderShape::None,
            initial_letter: crate::property::InitialLetter::Normal,
            // CSS Transforms Level 1 §4: transform is initially `none` (an empty list).
            transform: empty_transform_list(),
            // CSS Transforms Level 2 §5.1: translate, rotate and scale are initially `none`.
            translate: None,
            rotate: None,
            scale: None,
            transform_origin: CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                vertical: CssPositionOffset::Start(Length::Percent(50.0)),
            },
            transform_origin_z: Length::Px(0.0),
            transform_box: TransformBox::ViewBox,
            shape_outside: ShapeOutside::None,
            shape_margin: Length::Px(0.0),
            shape_image_threshold: 0.0,
            corner_shape: [CornerShape::Round; 4],
            text_box_trim: TextBoxTrim::None,
            text_box_edge: TextBoxEdge::Auto,
            offset_path: OffsetPath::None,
            offset_distance: LengthPercentageOrCalc::Length(Length::Px(0.0)),
            offset_position: OffsetPosition::Normal,
            offset_anchor: OffsetAnchor::Auto,
            offset_rotate: OffsetRotate::AUTO,
            // CSS Filter Effects Level 1 §5: filter is initially `none` (an empty list).
            filter: empty_filter_list(),
            backdrop_filter: empty_filter_list(),
            // CSS Tables 3 §4: table-layout is initially `auto` and is not inherited.
            table_layout: TableLayoutValue::Auto,
            // CSS Overflow 3 §5.1: text-overflow is initially `clip` and is not inherited.
            text_overflow: TextOverflowValue::Clip,
            line_clamp: LineClamp::None,
            webkit_box_orient: WebkitBoxOrient::Horizontal,
            gap_rules: crate::property::GapRules::INITIAL,
            // CSS Tables 3 §6: border-collapse is initially `separate`. For nodes with a parent,
            // `Self::inherit_from` replaces it with the inherited value.
            border_collapse: BorderCollapseValue::Separate,
            // CSS Tables 3 §6.1: border-spacing is initially `0` on both axes (0px). For nodes
            // with a parent, `Self::inherit_from` replaces it with the inherited value.
            border_spacing: BorderSpacingValue::new(Length::Px(0.0), Length::Px(0.0)),
            // CSS Tables 3 §7: caption-side is initially `top`. For nodes with a parent,
            // `Self::inherit_from` replaces it with the inherited value.
            caption_side: CaptionSideValue::Top,
            // CSS Tables 3 §8: empty-cells is initially `show`. For nodes with a parent,
            // `Self::inherit_from` replaces it with the inherited value.
            empty_cells: EmptyCellsValue::Show,
            column_count: ColumnCountValue::Auto,
            column_fill: ColumnFillValue::Balance,
            text_group_align: TextGroupAlign::None,
            column_span: ColumnSpanValue::None,
            aspect_ratio: AspectRatioValue::AUTO,
            column_rule: INITIAL_BORDER,
            column_width: ColumnWidthValue::Auto,
            column_height: ColumnWidthValue::Auto,
            column_wrap: ColumnWrapValue::Auto,
            blockified: false,
            inside_multicol: false,
            parent_horizontal_block_children: true,
            parent_horizontal_children: false,
            parent_ruby_writing_mode: WritingMode::HorizontalTb,
        }
    }

    /// Build a child node's initial staging values from its parent's
    /// [`ComputedValues`].
    ///
    /// - Seed **inherited** properties from the parent's computed values.
    ///   Length-bearing `font_size`, `line_height`, `text_indent`,
    ///   `letter_spacing`, `word_spacing`, and `tab_size` are lifted to
    ///   specified representations by `lift_font_size`,
    ///   `lift_line_height`,
    ///   `lift_text_indent`,
    ///   `lift_letter_spacing`,
    ///   `lift_word_spacing`, and
    ///   `lift_tab_size`. Since `Px` and `Percent` are fixed
    ///   points of absolutization, passing through phase 2/3 does not apply
    ///   the conversion twice (see each function's docs).
    /// - Set **non-inherited** properties to the values in [`Self::initial`].
    ///
    /// The field docs of [`ComputedValues`] define the canonical
    /// classification. When adding a property, update this function,
    /// [`Self::initial`], and [`Self::finalize`] together: the first two cover
    /// all fields, and the last handles any required absolutization.
    ///
    /// **This function is the only implementation of the classification.**
    /// The public [`ComputedValues::inherit_from`] is a thin wrapper around
    /// this function and [`Self::finalize`]; do not duplicate the classification.
    ///
    /// [`ComputedValues::inherit_from`]: crate::computed::ComputedValues::inherit_from
    ///
    /// **Do not seed inherited fields from [`Self::initial`].** See the D5
    /// invariant in the `Self` docs.
    pub fn inherit_from(parent: &ComputedValues) -> Self {
        // Initialize with an explicit struct literal. "Simplifying" this to `..Self::initial()`
        // would allocate and then drop a `font_family` Vec before cloning the parent's value
        // (this comment moved here from `ComputedValues::inherit_from`). Since `font_family`
        // became `Arc<Vec<FontFamilyName>>`, that particular allocation/drop no longer occurs:
        // `initial_font_family()` only increments the shared slot. The rule still stands
        // independently: enumerating fields makes additions easier to audit, and a future field
        // may again carry an owned heap allocation. This runs once per node, so needless
        // allocations would regress by O(N). **Do not replace the literal with
        // `..Self::initial()` just to remove 15 lines.**
        Self {
            // ── inherited: seed from the parent's computed values ───────────────
            color: parent.color,
            color_modern: parent.color_modern,
            font_family: parent.font_family.clone(),
            // Losslessly lift a computed `<length>` to specified `Px`, a fixed point.
            font_size: lift_font_size(parent.font_size),
            font_size_calc: None,
            font_size_keyword: parent.inherited_font_size_keyword(),
            font_size_keyword_declared: false,
            // D5: `bolder` and `lighter` resolve against this value.
            font_weight: parent.font_weight,
            line_height: lift_line_height(parent.line_height),
            // CSS Lists 3 §3: both list-style longhands are inherited.
            list_style_type: parent.list_style_type.clone(),
            list_style_position: parent.list_style_position,
            list_style_image: parent.list_style_image.clone(),
            // Do not resolve `match-parent` here; simply copy it. After all winners are applied,
            // `finalize` or `finalize_as_root` resolves it using an explicit parent
            // `ComputedValues` (see "differs from D5" in the `Self` docs).
            text_align: parent.text_align,
            // CSS Text Decoration 4: text-decoration-skip-ink is inherited.
            text_decoration_skip_ink: parent.text_decoration_skip_ink,
            // CSS Text Decoration 4: text-decoration-skip-spaces is inherited.
            text_decoration_skip_spaces: parent.text_decoration_skip_spaces,
            // CSS Text 3 §8.2.1: hanging-punctuation is inherited.
            hanging_punctuation: parent.hanging_punctuation,
            // CSS Text 4: text-autospace is inherited.
            text_autospace: parent.text_autospace,
            // CSS Text 4: word-space-transform is inherited.
            word_space_transform: parent.word_space_transform,
            // CSS Text 4: text-spacing-trim is inherited.
            text_spacing_trim: parent.text_spacing_trim,
            // CSS Text 3 §6.2 / §6.1: both are inherited keywords copied directly.
            text_justify: parent.text_justify,
            text_align_last: parent.text_align_last,
            direction: parent.direction,
            // CSS Writing Modes 4 §3.2: writing-mode is inherited. Seed from
            // the parent's preserved computed keyword; `parent.writing_mode`
            // remains the separate renderer-facing horizontal-tb fallback.
            writing_mode: parent.cssom_writing_mode,
            ruby_position: parent.ruby_position,
            // CSS Text 3 §8.1: text-indent is inherited. Lift mixed calc
            // terms without reapplying the parent's em basis to the child.
            text_indent: lift_text_indent(parent.text_indent),
            text_indent_hanging: parent.text_indent_hanging,
            text_indent_each_line: parent.text_indent_each_line,
            // CSS Fonts 4 §2.4: font-style is inherited.
            font_style: parent.font_style,
            font_kerning: parent.font_kerning,
            // CSS Fonts 4 §8.1: font-optical-sizing is inherited.
            font_optical_sizing: parent.font_optical_sizing,
            // CSS Fonts 4 §9.3: font-variant-emoji is inherited.
            font_variant_emoji: parent.font_variant_emoji,
            // CSS Fonts 4 §6.13: font-language-override is inherited.
            font_language_override: parent.font_language_override.clone(),
            // CSS Fonts 4 §6.4: font-variant-ligatures is inherited.
            font_variant_ligatures: parent.font_variant_ligatures,
            font_synthesis: parent.font_synthesis,
            font_variant_position: parent.font_variant_position,
            font_palette: parent.font_palette.clone(),
            font_variant_numeric: parent.font_variant_numeric,
            font_variant_east_asian: parent.font_variant_east_asian,
            font_variation_settings: parent.font_variation_settings.clone(),
            font_feature_settings: parent.font_feature_settings.clone(),
            // CSS Fonts Module Level 3 §6.6: font-variant-caps is inherited.
            font_variant_caps: parent.font_variant_caps,
            // CSS Text Module Level 3 §2.1: text-transform is inherited.
            text_transform: parent.text_transform,
            // CSS Writing Modes 3 §9.1: text-combine-upright is inherited.
            text_combine_upright: parent.text_combine_upright,
            // CSS Writing Modes 3 §5.1: text-orientation is inherited.
            text_orientation: parent.text_orientation,
            // CSS Display 3 §4: visibility is inherited.
            visibility: parent.visibility,
            image_rendering: parent.image_rendering,
            // CSS Text 3 §5.1: word-break is inherited.
            word_break: parent.word_break,
            // CSS Text 3 §5.3: line-break is inherited.
            line_break: parent.line_break,
            // CSS Text 3 §5.4: overflow-wrap is inherited.
            overflow_wrap: parent.overflow_wrap,
            // CSS Text 3 letter-spacing and CSS Text 4 word-spacing are inherited.
            // Both preserve computed percentages and mixed calcs through their
            // corresponding lift helpers; the absolute layout fallback remains
            // separate in `ComputedValues::word_spacing`.
            letter_spacing: lift_letter_spacing(parent.letter_spacing_computed),
            word_spacing: lift_word_spacing(parent.word_spacing_computed),
            // CSS Text Module Level 3 §4.2: tab-size is inherited. Lift a computed `<number>` or
            // `<length>` into its specified representation, as for `lift_line_height`.
            tab_size: lift_tab_size(parent.tab_size),
            // CSS Text 3 §3: white-space is inherited.
            white_space: parent.white_space,
            // CSS Text 4 white-space-collapse is inherited.
            white_space_collapse: parent.white_space_collapse,
            text_wrap: parent.text_wrap,
            text_wrap_style: parent.text_wrap_style,
            // Both effective halves are inherited; a declaration on this
            // element overrides them in `apply_winners`.
            effective_white_space_collapse: parent.effective_white_space_collapse,
            effective_text_wrap_mode: parent.effective_text_wrap_mode,
            // CSS Tables 3 §6: border-collapse is an inherited keyword; copy it directly without
            // a lift, as for visibility.
            border_collapse: parent.border_collapse,
            // CSS Tables 3 §6.1: border-spacing is inherited. Lift the two computed lengths into
            // specified values, as for the `Length` arm of tab_size.
            border_spacing: lift_border_spacing(parent.border_spacing),
            // CSS Tables 3 §7: caption-side is an inherited keyword; copy it directly without a
            // lift, as for visibility.
            caption_side: parent.caption_side,
            // CSS Tables 3 §8: empty-cells is an inherited keyword; copy it directly without a
            // lift, as for visibility.
            empty_cells: parent.empty_cells,
            // CSS Multi-column Layout 1: all three multicol properties are non-inherited.
            column_count: ColumnCountValue::Auto,
            column_fill: ColumnFillValue::Balance,
            text_group_align: TextGroupAlign::None,
            column_span: ColumnSpanValue::None,
            aspect_ratio: AspectRatioValue::AUTO,
            column_rule: INITIAL_BORDER,
            column_width: ColumnWidthValue::Auto,
            column_height: ColumnWidthValue::Auto,
            column_wrap: ColumnWrapValue::Auto,
            blockified: false,
            inside_multicol: parent.multicol_flow,
            parent_horizontal_block_children: parent.horizontal_block_children,
            parent_horizontal_children: parent.horizontal_children,
            parent_ruby_writing_mode: parent.ruby_writing_mode,
            // CSS Text 3 §5.3: hyphens is inherited.
            hyphens: parent.hyphens,
            // CSS Text 4: hyphenate-character is inherited.
            hyphenate_character: parent.hyphenate_character.clone(),
            // CSS Text 4: hyphenate-limit-chars is inherited as computed values.
            hyphenate_limit_chars: parent.hyphenate_limit_chars,
            // CSS Content 3 §2.4.1: quotes is inherited; only increment the Arc reference count,
            // as for `ComputedValues::font_family`.
            quotes: parent.quotes.clone(),
            quotes_auto: parent.quotes_auto,
            // CSS Fragmentation Module Level 3 §3.3: both orphans and widows are inherited.
            orphans: parent.orphans,
            widows: parent.widows,
            // CSS Text Decoration Module Level 3 §4: text-shadow is inherited. The parent's
            // computed list is already absolute, so it is kept as it is, shared, rather than
            // lifted back into specified items and resolved again on every node.
            text_shadow: SpecifiedTextShadow::Inherited(parent.text_shadow.clone()),
            // CSS Text Decoration 4 §2.8: text-underline-offset is inherited.
            text_underline_offset: lift_text_underline_offset(parent.text_underline_offset),
            text_underline_position: parent.text_underline_position,
            text_emphasis_position: parent.text_emphasis_position,
            text_emphasis_style: parent.text_emphasis_style.clone(),
            text_emphasis_color: parent.text_emphasis_color,
            // ── non-inherited: use initial values ──────────────────────────────────
            // CSS Writing Modes 3 §2.2: unicode-bidi is non-inherited.
            unicode_bidi: UnicodeBidi::Normal,
            background_color: CssColor::TRANSPARENT,
            background_color_expression: None,
            contextual_colors: Vec::new(),
            display: DisplayValue::Inline,
            counter_reset: empty_counter_reset_entries(),
            counter_increment: empty_counter_entries(),
            counter_set: empty_counter_entries(),
            content: empty_content_list(),
            string_set: empty_string_set_entries(),
            running_templates: Vec::new(),
            position: PositionValue::Static,
            padding: Sides::all(LengthPercentageOrCalc::Length(Length::Px(0.0)).into()),
            margin: Sides::all(LengthOrAuto::Length(Length::Px(0.0))),
            border: Sides::all(INITIAL_BORDER),
            border_width_is_computed: [false; 5],
            border_radius: BorderRadius {
                top_left: Length::Px(0.0).into(),
                top_right: Length::Px(0.0).into(),
                bottom_right: Length::Px(0.0).into(),
                bottom_left: Length::Px(0.0).into(),
            },
            box_shadow: empty_box_shadow_list(),
            outline: Outline {
                width: Length::Px(BORDER_WIDTH_MEDIUM_PX),
                style: OutlineStyle::None,
                color: OutlineColor::Invert,
            },
            // CSS UI 3 §4.5: outline-offset is non-inherited, initially `0`.
            outline_offset: Length::Px(0.0),
            overflow_clip_margin: crate::property::OverflowClipMargin::INITIAL,
            width: LengthOrAuto::Auto,
            height: LengthOrAuto::Auto,
            max_width: LengthOrAuto::Auto,
            max_height: LengthOrAuto::Auto,
            min_width: LengthOrAuto::Auto,
            min_height: LengthOrAuto::Auto,
            min_block_size: None,
            min_inline_size: None,
            max_inline_size: None,
            max_block_size: None,
            inline_size: None,
            size_precedence: SizePrecedence::default(),
            block_size: None,
            keeps_block_size_keywords: false,
            height_keyword: None,
            top: LengthOrAuto::Auto,
            right: LengthOrAuto::Auto,
            bottom: LengthOrAuto::Auto,
            left: LengthOrAuto::Auto,
            box_sizing: BoxSizing::ContentBox,
            // non-inherited (CSS Overflow 3 §3.1).
            overflow: OverflowXY::both(OverflowValue::Visible),
            // non-inherited (CSS Text Decoration Module Level 3 §2.1/§2.2/
            // §2.3, all "Inherited: no").
            text_decoration_line: TextDecorationLine::NONE,
            text_decoration_style: TextDecorationStyle::Solid,
            text_decoration_color: TextDecorationColor::CurrentColor,
            text_decoration_thickness: TextDecorationThickness::Auto,
            // non-inherited (CSS Text Decoration 4 §2.9.1 "Inherited: no").
            text_decoration_inset: TextDecorationInset::Lengths {
                start: Length::Px(0.0),
                end: Length::Px(0.0),
            },
            // non-inherited (CSS 2.1 §10.8.1 "Inherited: no").
            vertical_align: VerticalAlign::Baseline,
            // non-inherited (CSS2 §9.9.1 "Inherited: no").
            z_index: ZIndexValue::Auto,
            // non-inherited (CSS Fragmentation Module Level 3 §3.1 / §3.2
            // "Inherited: no").
            break_before: BreakBetween::Auto,
            break_after: BreakBetween::Auto,
            break_inside: BreakInside::Auto,
            // `page` is non-inherited (CSS Paged Media 3 §8.1).
            page: PageValue::Auto,
            // non-inherited (CSS2 §9.5.1 / §9.5.2 "Inherited: no", both).
            float: FloatValue::None,
            clear: ClearValue::None,
            // non-inherited (CSS Flexible Box Layout Module Level 1 §5.1/
            // §5.2/§7.2.1/§7.2.2/§7.2.3, all "Inherited: no").
            flex_direction: FlexDirectionValue::Row,
            flex_wrap: FlexWrapValue::NoWrap,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: FlexBasisValue::Auto,
            order: 0,
            // non-inherited (CSS Box Alignment Module Level 3 §5.1/§5.1/
            // §7.2/§6.2, all "Inherited: no").
            justify_content: ContentAlignmentValue::Normal,
            align_content: ContentAlignmentValue::Normal,
            align_items: SelfAlignmentValue::Normal,
            align_self: AlignSelfValue::Auto,
            // non-inherited (CSS Box Alignment Module Level 3 §8.1,
            // "Inherited: no").
            row_gap: LengthOrNormal::Normal,
            column_gap: LengthOrNormal::Normal,
            // non-inherited (CSS Box Sizing 4 §5, "Inherited: no").
            contain_intrinsic_width: ContainIntrinsicSize::NONE,
            contain_intrinsic_height: ContainIntrinsicSize::NONE,
            // non-inherited (CSS Grid Layout Module Level 1 §7.2/§7.3/§7.6/
            // §7.7/§8.3, all "Inherited: no").
            grid_template_columns: GridTemplateTracks::None,
            grid_template_rows: GridTemplateTracks::None,
            grid_template_areas: GridTemplateAreasValue::None,
            grid_auto_columns: initial_grid_auto_track_list(),
            grid_auto_rows: initial_grid_auto_track_list(),
            grid_auto_flow: GridAutoFlowValue::Row,
            grid_row_start: GridLineValue::Auto,
            grid_row_end: GridLineValue::Auto,
            grid_column_start: GridLineValue::Auto,
            grid_column_end: GridLineValue::Auto,
            // non-inherited (CSS Box Alignment Module Level 3 §7.1/§6.1,
            // "Inherited: no").
            justify_items: SelfAlignmentValue::Normal,
            justify_self: AlignSelfValue::Auto,
            // non-inherited (CSS Backgrounds and Borders 3 §2.3/§2.4/§2.5/§2.6/
            // §2.7/§2.8/§2.9, all "Inherited: no") — child starts from spec
            // initial, same as `background_color` above.
            background_repeat: None,
            background_attachment: None,
            background_clip: None,
            background_origin: None,
            background_blend_mode: None,
            background_size: None,
            background_position_x: None,
            background_position_y: None,
            background_image: None,
            border_image_source: BackgroundImage::None,
            border_image_slice: BorderImageSlice::INITIAL,
            border_image_width: BORDER_IMAGE_WIDTH_INITIAL,
            border_image_outset: BORDER_IMAGE_OUTSET_INITIAL,
            border_image_repeat: BorderImageRepeat::INITIAL,
            // non-inherited (CSS Images Module Level 3 §5.1/§5.2, both
            // "Inherited: no") — child starts from spec initial, same as
            // `background_repeat` above.
            object_fit: ObjectFit::Fill,
            object_position: CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                vertical: CssPositionOffset::Start(Length::Percent(50.0)),
            },
            // non-inherited (CSS Color 4 §3.3 "Inherited: no").
            opacity: 1.0,
            // non-inherited (CSS Compositing and Blending Level 1 §3.4.2
            // "Inherited: no").
            isolation: Isolation::Auto,
            box_decoration_break: BoxDecorationBreak::Slice,
            // non-inherited (CSS Compositing and Blending Level 1 §3.4.1
            // "Inherited: no").
            mix_blend_mode: MixBlendMode::Normal,
            // non-inherited (CSS Containment 2 §2 "Inherited: no").
            contain: Contain::NONE,
            container_type: ContainerType::Normal,
            // non-inherited (CSS Will Change 1 §3 "Inherited: no").
            will_change: WillChange::AUTO,
            // non-inherited (CSS Masking Level 1 §7 "Inherited: no").
            mask_image: None,
            mask_position: None,
            mask_size: None,
            mask_repeat: None,
            mask_origin: None,
            mask_clip: None,
            mask_composite: None,
            mask_mode: None,
            // non-inherited (CSS Masking Level 1 §5.1 "Inherited: no").
            clip_path: ClipPath::None,
            border_shape: BorderShape::None,
            initial_letter: crate::property::InitialLetter::Normal,
            // non-inherited (CSS Transforms Level 1 §4 "Inherited: no").
            transform: empty_transform_list(),
            // non-inherited (CSS Transforms Level 2 §5.1 "Inherited: no").
            translate: None,
            rotate: None,
            scale: None,
            transform_origin: CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                vertical: CssPositionOffset::Start(Length::Percent(50.0)),
            },
            transform_origin_z: Length::Px(0.0),
            transform_box: TransformBox::ViewBox,
            shape_outside: ShapeOutside::None,
            shape_margin: Length::Px(0.0),
            shape_image_threshold: 0.0,
            corner_shape: [CornerShape::Round; 4],
            text_box_trim: TextBoxTrim::None,
            text_box_edge: parent.text_box_edge,
            offset_path: OffsetPath::None,
            offset_distance: LengthPercentageOrCalc::Length(Length::Px(0.0)),
            offset_position: OffsetPosition::Normal,
            offset_anchor: OffsetAnchor::Auto,
            offset_rotate: OffsetRotate::AUTO,
            // non-inherited (CSS Filter Effects Level 1 §5 "Inherited: no").
            filter: empty_filter_list(),
            backdrop_filter: empty_filter_list(),
            // non-inherited (CSS Tables 3 §4 "Inherited: no"), initially
            // `auto`: without a winner, the child always reverts to this value, as for float.
            table_layout: TableLayoutValue::Auto,
            // non-inherited (CSS Overflow 3 §5.1), initially `clip`.
            text_overflow: TextOverflowValue::Clip,
            line_clamp: LineClamp::None,
            webkit_box_orient: WebkitBoxOrient::Horizontal,
            gap_rules: crate::property::GapRules::INITIAL,
            // table_layout, text_overflow, line_clamp and webkit_box_orient are the
            // non-inherited members of this group. border_collapse is inherited
            // and was seeded in the inherited section above, like visibility.
        }
    }

    /// Absolutize a node **with a parent** into [`ComputedValues`]
    /// (**phase 2 → phase 3**).
    ///
    /// `parent` is the parent's [`ComputedValues`]. Its font size supplies the
    /// phase 2 reference; its `text_align` and `direction` resolve
    /// `match-parent` (see "Why the argument was widened" below for the change
    /// from `parent_font_size: ComputedLength` to `&ComputedValues`).
    /// `ctx.root_font_size` is the root element's computed font size. Use
    /// [`Self::finalize_as_root`] for the root itself: it has a different `rem`
    /// reference and the separate "computes to start" rule for `match-parent`.
    ///
    /// The parent provides the computed values needed for inherited
    /// properties such as `text-align: match-parent`. Lengths are resolved in
    /// the documented cascade phases: relative font-size values use the
    /// parent basis, while later relative values use this node's computed
    /// font size. The root uses [`Self::finalize_as_root`] because `rem` and
    /// `match-parent` have distinct root rules (CSS Text 3 §6.1).
    ///
    pub fn finalize(self, parent: &ComputedValues, ctx: &ResolveContext) -> ComputedValues {
        self.finalize_with(parent, ctx, None)
    }

    /// [`Self::finalize`], measuring `line-height: normal` with
    /// `normal_line_height` for the `lh` unit (see [`NormalLineHeight`]).
    pub fn finalize_with(
        mut self,
        parent: &ComputedValues,
        ctx: &ResolveContext,
        normal_line_height: Option<&dyn NormalLineHeight>,
    ) -> ComputedValues {
        if is_inter_character_annotation(
            box_display(self.display, self.float, self.blockified),
            parent,
        ) {
            self.writing_mode = WritingMode::VerticalRl;
        }
        // An inline box whose writing mode differs from its parent's cannot
        // flow in the parent's inline formatting context, so it computes to
        // `inline-block`, as browsers report it. The keywords are compared
        // as written: `vertical-lr` inside `vertical-rl` counts as a change.
        if self.display == DisplayValue::Inline && self.writing_mode != parent.cssom_writing_mode {
            self.display = DisplayValue::InlineBlock;
        }
        // Find the parent's line-height reference (CSS Values 4 §6.1.1 self-reference rule). Both
        // `lh` in phase 2 font-size and `lh` in phase 2.5 line-height use this same parent
        // reference. The parent is already resolved before this call in the parent-to-child tree
        // walk. Calculating its line height ahead of this node's font size does not violate phase
        // 2 → 2.5 order; only calculating **this node's own** line height before its own font
        // size would do that. See "The expected four stages" in the `mod@crate::resolve` module
        // docs.
        let parent_line_height_basis = parent.lh_basis();
        // Phase 2: absolutize font-size against the **parent** (the parent-metrics clause of CSS
        // Values 4 §6.1.1). `lh` uses `parent_line_height_basis`; `rlh` uses the tree-global
        // `ctx.root_line_height`. See the self-reference section for `lh` / `rlh` in the
        // `resolve_font_size` docs.
        let parent_ch_advance = normal_line_height.and_then(|measurer| {
            measurer.ch_advance(&ChFontKey {
                family: parent.font_family.clone(),
                size: parent.font_size,
                weight: parent.font_weight,
                style: parent.font_style,
                optical_sizing: parent.font_optical_sizing,
            })
        });
        let font_size_ctx = ctx.with_ch_advance(parent_ch_advance);
        let font_size = match self.keyword_font_size(&parent.font_family) {
            Some(size) => size,
            None => self.resolve_declared_font_size(
                parent.font_size,
                parent_line_height_basis,
                &font_size_ctx,
            ),
        };
        // Resolve text-align: match-parent (CSS Text 3 §6.1) for a node with a parent. The root's
        // "computes to start" branch is in `finalize_as_root`.
        let text_align = resolve_text_align_internal_center(
            resolve_text_align_match_parent(self.text_align, parent.text_align, parent.direction),
            parent.text_align,
        );
        // Phase 2.5: absolutize line-height. The `resolve_line_height` docs define why
        // self-referential `lh` uses the parent, while `rlh` uses the tree-global
        // `ctx.root_line_height`. Do not use that reference for this node's padding and other
        // phase 3 values: `absolutize_with` calculates **this node's own** reference with
        // `used_line_height_length(line_height, font_size)`.
        let ch_advance = normal_line_height.and_then(|measurer| {
            measurer.ch_advance(&ChFontKey {
                family: self.font_family.clone(),
                size: font_size,
                weight: self.font_weight,
                style: self.font_style,
                optical_sizing: self.font_optical_sizing,
            })
        });
        let element_ctx = ctx
            .with_ch_advance(ch_advance)
            .with_current_color_modern(self.color_modern);
        let line_height = resolve_line_height(
            self.line_height,
            font_size,
            parent_line_height_basis,
            &element_ctx,
        );
        let normal = self.measure_normal_line_height(
            line_height,
            font_size,
            Some(parent),
            normal_line_height,
        );
        // Phase 3: absolutize everything else against **this node's** font size and line height.
        self.absolutize_with(font_size, line_height, normal, text_align, &element_ctx)
    }

    /// The used length of `line-height: normal` for this node's first
    /// available font, when `line_height` is `normal`.
    ///
    /// A node whose font matches its parent's reuses the parent's measure, so
    /// a measurer runs only where the font changes, and a node resolved
    /// without one still gets its parent's measure for the same font.
    fn measure_normal_line_height(
        &self,
        line_height: ComputedLineHeight,
        font_size: ComputedLength,
        parent: Option<&ComputedValues>,
        measurer: Option<&dyn NormalLineHeight>,
    ) -> Option<ComputedLength> {
        if line_height != ComputedLineHeight::Normal {
            return None;
        }
        if let Some(parent) = parent.filter(|parent| {
            parent.normal_line_height.is_some()
                && parent.font_size == font_size
                && parent.font_weight == self.font_weight
                && parent.font_style == self.font_style
                && parent.font_optical_sizing == self.font_optical_sizing
                && (Arc::ptr_eq(&parent.font_family, &self.font_family)
                    || parent.font_family == self.font_family)
        }) {
            return parent.normal_line_height;
        }
        measurer?.normal_line_height(&ChFontKey {
            family: self.font_family.clone(),
            size: font_size,
            weight: self.font_weight,
            style: self.font_style,
            optical_sizing: self.font_optical_sizing,
        })
    }

    /// Phase 2's font size for a declaration other than an
    /// `<absolute-size>` keyword: a mixed `calc()` when one is declared, or
    /// else [`Self::font_size`], resolved against the parent's font size.
    fn resolve_declared_font_size(
        &self,
        parent_font_size: ComputedLength,
        self_reference_basis: Option<ComputedLength>,
        ctx: &ResolveContext,
    ) -> ComputedLength {
        match self.font_size_calc {
            Some(calc) => resolve_font_size_calc(calc, parent_font_size, self_reference_basis, ctx),
            None => resolve_font_size(self.font_size, parent_font_size, self_reference_basis, ctx),
        }
    }

    /// The phase 2 font size of a keyword-derived `font-size`, or `None` when
    /// the ordinary resolution of [`Self::font_size`] against the parent
    /// applies.
    ///
    /// A keyword-derived size depends on the `medium` of this node's own
    /// `font-family` (see [`crate::computed::FontSizeKeywordInfo`]). It is
    /// computed from the keyword information when this node declares the
    /// keyword itself, or when its family selects a different `medium` than
    /// the parent's family did. Otherwise the keyword information and the
    /// parent's size agree, and `em` / `%` / `larger` / `smaller` / inheritance
    /// keep scaling the parent's computed size as for any other parent.
    fn keyword_font_size(&self, parent_family: &[FontFamilyName]) -> Option<ComputedLength> {
        let info = self.font_size_keyword?;
        let medium = crate::computed::medium_font_size_px(&self.font_family);
        (self.font_size_keyword_declared
            || medium != crate::computed::medium_font_size_px(parent_family))
        .then(|| info.resolve(&self.font_family))
    }

    /// Absolutize a node **without a parent** (the root element).
    ///
    /// On the root element, `rem` uses **different** references in phases 2
    /// and 3. CSS Values 4 §6.1.1 "Font-relative Lengths"
    /// (<https://www.w3.org/TR/css-values-4/#font-relative-lengths>) says:
    ///
    /// > When used in the value of any font-\* property **on the element they
    /// > refer to**, the font-relative lengths resolve against the computed
    /// > metrics of the parent element—or against the computed metrics
    /// > corresponding to the initial values of the font and line-height
    /// > properties, if the element has no parent.
    ///
    /// - **Phase 2** (`font-size`): this is a font-\* property, and by
    ///   definition `rem` refers to the root element (§6.1.1: "Equal to the
    ///   computed value of the em unit on the root element."
    ///   <https://www.w3.org/TR/css-values-4/#rem>). Thus `font-size: Nrem` on
    ///   the root uses a font-relative length on the very element it refers
    ///   to, triggering the rule above: use the **initial value (16px)**.
    ///   `em` also uses the initial value because there is no parent.
    /// - **Phase 3** (other properties): `padding` and other box properties
    ///   are not font-\* properties. The special rule does not apply, so `rem`
    ///   uses its ordinary definition: the **root's computed font size**,
    ///   which is its own font size from phase 2. `em` likewise uses the font
    ///   size of "the element on which it is used", consistent with the same
    ///   section's statement that "The other font-relative lengths continue
    ///   to resolve against the element's own metrics when used in
    ///   line-height."
    ///
    /// For `html { font-size: 20px; padding: 2rem }`, the font size is 20px
    /// and the padding is 40px, **not** 16px × 2 = 32px. This is checked by
    /// `rem_on_root_element_box_property_uses_own_font_size` under
    /// [`mod@crate::cascade`].
    ///
    /// Font-relative units in the value of `line-height` **itself** have
    /// the same distinction. As the same section says, "The other
    /// font-relative lengths continue to resolve against the element's own
    /// metrics when used in line-height." Thus `em` and similar units still
    /// use its own font size in phase 2.5, as in `finalize`.
    /// **`lh` / `rlh` are exceptions.** The `resolve_line_height` docs are
    /// canonical for the spec text and their differing behavior; we only
    /// summarize here because previous summaries have drifted. With no
    /// parent, `line-height: 1lh` / `1rlh` on the root always falls back to
    /// the "initial values" (`line-height: normal`). Without font metrics,
    /// `normal` cannot become an absolute length (the same obstacle as
    /// `cap` / `rcap`), so this self-reference remains unresolved.
    ///
    /// A **box property** on the root, such as `padding: 1rlh`, is not
    /// covered by that self-reference rule: in phase 3 it may use `rlh`'s
    /// ordinary definition ("the root element's `lh`"), referring to its
    /// **own** resolved line height. This function therefore determines the
    /// root line height in phase 2.5 before constructing
    /// [`ResolveContext::with_root_line_height`] (see the body below).
    ///
    /// # `text-align: match-parent` on the root element
    ///
    /// CSS Text 3 §6.1 `#valdef-text-align-match-parent` verbatim continues
    /// past the parent-direction clause with: "Computes to start when
    /// specified on the root element." This is a **different** rule from the
    /// [`Self::finalize`] branch — it does not consult any parent's
    /// `text_align` / `direction` at all, because there is no parent to
    /// consult. [`crate::property::resolve_text_align_match_parent`] only
    /// implements the has-a-parent half; this function implements the
    /// no-parent half locally, matching the same "which entry point runs"
    /// split the `rem` basis already uses below.
    ///
    /// # Why this takes no arguments, and its precondition
    ///
    /// Both phases determine their reference values inside this function, so
    /// callers cannot pass the wrong values. **This relies on callers using
    /// it only for nodes that truly have no parent.** Discarding a parent's
    /// computed font size and using the initial value is valid only under
    /// §6.1.1's "if the element has no parent" rule.
    /// [`crate::cascade::walk_from`] checks this invariant with a
    /// `debug_assert` (see its `None` arm). The same no-parent precondition
    /// applies when `text-align: match-parent` becomes `start`: Raikiri uses
    /// `root_ctx == None` to detect the absence of an element ancestor.
    /// In a synthetic DOM, several elements can each be "roots" in this
    /// sense (see the `walk_from` docs); that same criterion decides
    /// whether `match-parent` has a parent.
    ///
    /// Viewport-percentage lengths resolve against the default viewport of
    /// [`ResolveContext::initial`]; use [`Self::finalize_as_root_in_viewport`]
    /// to give the actual one.
    pub fn finalize_as_root(self) -> ComputedValues {
        let ctx = ResolveContext::initial();
        self.finalize_as_root_in_viewport(ctx.viewport_width, ctx.viewport_height)
    }

    /// [`Self::finalize_as_root`] with a `width` × `height` CSS px viewport,
    /// the basis of the viewport-percentage lengths.
    ///
    /// The viewport is the only reference value this function takes from its
    /// caller: unlike the font-relative bases, it does not come from the
    /// element tree.
    pub fn finalize_as_root_in_viewport(self, width: f32, height: f32) -> ComputedValues {
        self.finalize_as_root_in_viewport_with(width, height, None)
    }

    /// [`Self::finalize_as_root_in_viewport`], measuring `line-height:
    /// normal` with `normal_line_height` for the `lh` and `rlh` units (see
    /// [`NormalLineHeight`]).
    pub fn finalize_as_root_in_viewport_with(
        self,
        width: f32,
        height: f32,
        normal_line_height: Option<&dyn NormalLineHeight>,
    ) -> ComputedValues {
        self.finalize_as_root_in_viewport_with_border_width_device_scale(
            width,
            height,
            normal_line_height,
            None,
        )
    }

    pub(crate) fn finalize_as_root_in_viewport_with_border_width_device_scale(
        self,
        width: f32,
        height: f32,
        normal_line_height: Option<&dyn NormalLineHeight>,
        border_width_device_scale: Option<f32>,
    ) -> ComputedValues {
        // Phase 2: with no parent, use the initial values. The `em` / `rem` reference follows the
        // parent-metrics clause of CSS Values 4 §6.1.1 quoted above. **That clause does not cover
        // `<percentage>`**: its subject is "the font-relative lengths", not percentages. The 24px
        // result for `html { font-size: 150% }` instead follows by combining CSS Fonts 4 §2.5
        // <https://www.w3.org/TR/css-fonts-4/#font-size-prop> ("Percentages: refer to parent
        // element's font size") with the use of initial values when there is no parent. Neither
        // section says this result explicitly. The `FontSize` arm of
        // `cascade::resolve_against_inherited` makes the same distinction for pages. All three
        // units consequently use 16px here. For `lh`, the root has no parent, so its
        // self-reference uses the initial values: `line-height: normal` in the initial font,
        // measured by `normal_line_height` (`None` when it cannot be measured), as with phase 2.5
        // below. `rlh` on the root refers to itself under the ordinary definition of `rlh` (only
        // the root can be its own referent; see the `resolve_font_size` docs), so it takes the
        // same basis through `root_line_height`.
        let initial_font_size = ComputedLength(crate::computed::INITIAL_FONT_SIZE_PX);
        // Measured only when a self-referential `lh` / `rlh` needs it.
        let self_referential = |length: &Length| matches!(length, Length::Lh(_) | Length::Rlh(_));
        let calc_self_referential = |calc: &RelativeCalcLengthPercentage| {
            calc.relative_terms()
                .any(|(unit, _)| matches!(unit, RelativeCalcUnit::Lh | RelativeCalcUnit::Rlh))
        };
        let initial_line_height = normal_line_height
            .filter(|_| {
                self_referential(&self.font_size)
                    || self
                        .font_size_calc
                        .is_some_and(|calc| calc_self_referential(&calc))
                    || match &self.line_height {
                        LineHeight::Length(l) => self_referential(l),
                        LineHeight::Calc(calc) => calc_self_referential(calc),
                        _ => false,
                    }
            })
            .and_then(|measurer| {
                measurer.normal_line_height(&ChFontKey {
                    family: initial_font_family(),
                    size: initial_font_size,
                    weight: 400.0,
                    style: FontStyle::Normal,
                    optical_sizing: FontOpticalSizing::Auto,
                })
            });
        let initial_ch_advance = normal_line_height.and_then(|measurer| {
            measurer.ch_advance(&ChFontKey {
                family: initial_font_family(),
                size: initial_font_size,
                weight: 400.0,
                style: FontStyle::Normal,
                optical_sizing: FontOpticalSizing::Auto,
            })
        });
        let initial = ResolveContext {
            root_line_height: initial_line_height,
            ch_advance: initial_ch_advance,
            ..ResolveContext::initial()
        }
        .with_viewport(width, height)
        .with_vertical_root(self.writing_mode.is_vertical())
        .with_border_width_device_scale(border_width_device_scale);
        // The root's parent is the initial style, whose `font-family` is
        // `initial_font_family()`.
        let font_size = match self.keyword_font_size(&initial_font_family()) {
            Some(size) => size,
            None => {
                self.resolve_declared_font_size(initial_font_size, initial_line_height, &initial)
            }
        };
        let ch_advance = normal_line_height.and_then(|measurer| {
            measurer.ch_advance(&ChFontKey {
                family: self.font_family.clone(),
                size: font_size,
                weight: self.font_weight,
                style: self.font_style,
                optical_sizing: self.font_optical_sizing,
            })
        });
        // CSS Text 3 §6.1: "Computes to start when specified on the root element." This special
        // case does not consult any parent text_align or direction and stays local to this
        // function (see the docs above).
        let text_align = match self.text_align {
            TextAlign::MatchParent | TextAlign::Inherit => TextAlign::Start,
            TextAlign::InternalCenter => TextAlign::Center,
            other => other,
        };
        // Phase 2.5: with no parent, `lh` / `rlh` in the value of `line-height` itself use the
        // initial values' line height as their self-reference basis (see above). Other
        // font-relative units, such as `em`, still use this element's own font size through the
        // same `resolve_line_height` call as in `finalize`.
        // `rem` in `line-height` refers to the root's own computed font size,
        // since the initial-value basis applies to `font-size` alone.
        let line_height_ctx = ResolveContext {
            root_font_size: font_size,
            ch_advance,
            ..initial
        };
        let line_height = resolve_line_height(
            self.line_height,
            font_size,
            initial_line_height,
            &line_height_ctx,
        );
        // Phase 3 context: `rem` uses the root element's computed font size (its own); `rlh`
        // similarly uses its resolved line height. Box properties are outside the self-reference
        // rule above. `used_line_height_length` derives the same value as the `child_ctx` that
        // `crate::cascade::walk_from` supplies to children.
        // `rlh_on_root_element_matches_child_root_line_height_basis` under `mod@crate::cascade`
        // checks that the two agree.
        let normal =
            self.measure_normal_line_height(line_height, font_size, None, normal_line_height);
        let own_line_height = used_line_height_length_or(line_height, font_size, normal);
        let ctx = ResolveContext::with_root_line_height(font_size, own_line_height)
            .with_ch_advance(ch_advance)
            .with_viewport(width, height)
            .with_vertical_root(self.writing_mode.is_vertical())
            .with_border_width_device_scale(border_width_device_scale)
            .with_current_color_modern(self.color_modern);
        self.absolutize_with(font_size, line_height, normal, text_align, &ctx)
    }

    /// Phase 3: absolutize remaining values against this node's resolved
    /// computed `font-size` and `line-height`.
    ///
    /// This function **intentionally takes no `parent`** (see guarantee 1 in
    /// the [`Self::finalize`] docs). Its caller ([`Self::finalize`] or
    /// [`Self::finalize_as_root`]) has already resolved `match-parent` in
    /// `text_align`; this function passes it through without duplicating the
    /// resolution logic. The callers have different branches, so moving that
    /// logic here would require root detection and weaken the locality
    /// described under "Why this takes no arguments" above.
    ///
    /// Similarly, `line_height` is **this node's** [`ComputedLineHeight`],
    /// resolved by the caller in phase 2.5. [`used_line_height_length`](crate::resolve::used_line_height_length)
    /// converts it to the absolute `own_line_height` used to resolve `lh` on
    /// padding, margin, border, width and height. The caller computes it
    /// first (rather than calling `resolve_line_height` here) because
    /// `padding: 1lh` needs the **already resolved** line height of this
    /// node. Passing it in, like `font_size`, preserves that order.
    /// Fold `inline-size` / `block-size` into `width` / `height` and return
    /// their mapping for a vertical writing mode.
    ///
    /// Layout runs vertical content on horizontal axes except where it lays
    /// out vertical lines itself, so `width` / `height` keep the horizontal
    /// mapping. In `vertical-rl` / `vertical-lr`, the returned physical
    /// `(width, height)` follows CSS Logical Properties 1 §4.1
    /// (<https://www.w3.org/TR/css-logical-1/#dimension-properties>): the
    /// inline size is the physical height. A logical size and the physical
    /// size on the same axis compete in cascade order, as `min-block-size`
    /// does below. The block size keeps `min-content`, `max-content` and
    /// `fit-content` as the physical width, where `height` and the horizontal
    /// mapping compute them to `auto`.
    fn map_logical_preferred_sizes(&mut self) -> Option<(LengthOrAuto, LengthOrAuto)> {
        let declared_height = self.height.clone();
        let declared_block_size = self.block_size.clone();
        let keeps_keywords = self.keeps_block_size_keywords;
        let marks_keyword = |size| {
            if keeps_keywords {
                None
            } else {
                content_keyword(size)
            }
        };
        if !self.keeps_block_size_keywords {
            self.height = without_sizing_keyword(self.height.clone());
            self.block_size = self.block_size.take().map(without_sizing_keyword);
        }
        let inline_size = self.inline_size.take();
        let block_size = self.block_size.take();
        let precedence = self.size_precedence;
        if inline_size.is_none()
            && block_size.is_none()
            && precedence.inline_size.is_none()
            && precedence.block_size.is_none()
        {
            self.height_keyword = marks_keyword(declared_height);
            return None;
        }
        let pick = |physical, physical_rank, logical, logical_rank| {
            pick_by_precedence(
                physical,
                physical_rank,
                logical,
                logical_rank,
                LengthOrAuto::Auto,
            )
        };
        // The block size of a vertical box is its physical width, which keeps its sizing
        // keywords as `width` does: only an `auto` width is stretched between the `left` and
        // `right` of an out-of-flow box.
        let vertical = self.writing_mode.is_vertical().then(|| {
            (
                pick(
                    self.width.clone(),
                    precedence.width,
                    declared_block_size.clone(),
                    precedence.block_size,
                ),
                pick(
                    self.height.clone(),
                    precedence.height,
                    inline_size.clone(),
                    precedence.inline_size,
                ),
            )
        });
        self.width = pick(
            self.width.clone(),
            precedence.width,
            inline_size.clone(),
            precedence.inline_size,
        );
        self.height = pick(
            self.height.clone(),
            precedence.height,
            block_size,
            precedence.block_size,
        );
        // The physical height: the block size in a horizontal writing mode, the inline size
        // in a vertical one. Layout of a vertical box reads `self.height` above instead, which
        // keeps the horizontal mapping, but the stretch the mark stands for follows the
        // physical height.
        let (logical, logical_rank) = if self.writing_mode.is_vertical() {
            (inline_size, precedence.inline_size)
        } else {
            (declared_block_size, precedence.block_size)
        };
        self.height_keyword = marks_keyword(pick(
            declared_height,
            precedence.height,
            logical,
            logical_rank,
        ));
        vertical
    }

    /// Map `min-inline-size`, `max-inline-size` and `max-block-size` onto the
    /// physical minimum and maximum sizes on their axes.
    ///
    /// A logical limit and the physical limit it maps to share one computed
    /// value (CSS Logical Properties 1 §4), so the one declared later in
    /// cascade order wins; see [`logical_size_wins`]. The axes are the
    /// physical ones of the box's own `writing-mode`.
    fn map_logical_limits(&mut self) {
        let min_inline_size = self.min_inline_size.take();
        let max_inline_size = self.max_inline_size.take();
        let max_block_size = self.max_block_size.take();
        let precedence = self.size_precedence;
        // The physical limit on each logical limit's axis, with its precedence:
        // the inline axis is the width in horizontal writing and the height in
        // vertical writing.
        let (min_inline, max_inline, max_block) = if self.writing_mode.is_vertical() {
            (
                (&mut self.min_height, precedence.min_height),
                (&mut self.max_height, precedence.max_height),
                (&mut self.max_width, precedence.max_width),
            )
        } else {
            (
                (&mut self.min_width, precedence.min_width),
                (&mut self.max_width, precedence.max_width),
                (&mut self.max_height, precedence.max_height),
            )
        };
        let share = |(physical, physical_rank): (&mut LengthOrAuto, _), logical, logical_rank| {
            *physical = pick_by_precedence(
                physical.clone(),
                physical_rank,
                logical,
                logical_rank,
                LengthOrAuto::Auto,
            );
        };
        share(min_inline, min_inline_size, precedence.min_inline_size);
        share(max_inline, max_inline_size, precedence.max_inline_size);
        share(max_block, max_block_size, precedence.max_block_size);
    }

    /// Record (`Some`) or clear (`None`) the symbolic color of the `key`
    /// longhand, replacing any earlier one.
    pub(crate) fn set_contextual_color(
        &mut self,
        key: crate::property::PropertyKey,
        source: Option<SmolStr>,
    ) {
        self.contextual_colors.retain(|color| color.key != key);
        if let Some(source) = source {
            self.contextual_colors
                .push(crate::property::ContextualColor { source, key });
        }
    }

    /// Resolve each recorded symbolic color against this element's `color`
    /// and store it in its longhand field.
    fn resolve_contextual_colors(&mut self) {
        for color in std::mem::take(&mut self.contextual_colors) {
            if let Some(value) = color.resolved_value(self.color) {
                crate::cascade::apply_value(value, self);
            }
        }
        self.resolve_gap_rule_color_sources();
    }

    /// Resolve the color functions of the gap rule color lists that refer to
    /// `currentcolor` against this element's `color`, and the single color
    /// that mirrors each list's first value.
    fn resolve_gap_rule_color_sources(&mut self) {
        use crate::property::GapRuleListItem;
        let Some(lists) = self.gap_rules.lists.as_mut() else {
            return;
        };
        if lists.color_sources.iter().all(Option::is_none) {
            return;
        }
        let lists = Arc::make_mut(lists);
        for axis in 0..2 {
            let (Some(sources), Some(colors)) = (
                lists.color_sources[axis].take(),
                lists.colors[axis].as_ref(),
            ) else {
                continue;
            };
            let mut sources = sources.iter();
            let resolved: crate::property::GapRuleValueList<BorderColor> = colors
                .iter()
                .map(|item| GapRuleListItem {
                    repeat: item.repeat,
                    values: item
                        .values
                        .iter()
                        .map(|&color| {
                            sources
                                .next()
                                .and_then(Option::as_deref)
                                .and_then(|source| {
                                    crate::property::resolve_contextual_color(source, self.color)
                                })
                                .map_or(color, BorderColor::Resolved)
                        })
                        .collect(),
                })
                .collect();
            let single = if axis == 0 {
                &mut self.column_rule.color
            } else {
                &mut self.gap_rules.row_rule.color
            };
            let first = resolved.iter().find_map(|item| item.values.first());
            *single = first.copied().unwrap_or(*single);
            lists.colors[axis] = Some(resolved);
        }
    }

    fn absolutize_with(
        mut self,
        font_size: ComputedLength,
        line_height: ComputedLineHeight,
        normal_line_height: Option<ComputedLength>,
        text_align: TextAlign,
        ctx: &ResolveContext,
    ) -> ComputedValues {
        let vertical_logical_size = self.map_logical_preferred_sizes();
        self.map_logical_limits();
        self.resolve_contextual_colors();
        // Reference for `1lh` on padding, margin, border, width and height. `rlh` uses the
        // tree-global `ctx.root_line_height`, so this local reference is only needed here.
        let own_line_height =
            used_line_height_length_or(line_height, font_size, normal_line_height);
        let column_width = resolve_column_width(self.column_width, font_size, own_line_height, ctx);
        let column_height =
            resolve_column_width(self.column_height, font_size, own_line_height, ctx);
        let letter_spacing_computed =
            resolve_letter_spacing(self.letter_spacing, font_size, own_line_height, ctx);
        // A percentage is of the font size of the text the spacing applies
        // to (CSS Text 4 §8.2), and an inherited percentage stays one until
        // here, so this element's own font size resolves it.
        let letter_spacing = ComputedLength(match letter_spacing_computed {
            crate::resolve::ComputedLetterSpacing::Px(px) => px,
            crate::resolve::ComputedLetterSpacing::Percent(percent) => {
                percent / 100.0 * font_size.px()
            }
            crate::resolve::ComputedLetterSpacing::Calc(calc) => {
                calc.px + calc.percent / 100.0 * font_size.px()
            }
        });
        let word_spacing_computed =
            resolve_word_spacing(self.word_spacing, font_size, own_line_height, ctx);
        let word_spacing = match self.word_spacing {
            LetterSpacingValue::Normal => ComputedLength::ZERO,
            LetterSpacingValue::Length(length) => {
                resolve_length(length, font_size, own_line_height, ctx)
            }
            LetterSpacingValue::Calc(_) => ComputedLength::ZERO,
        };
        let text_indent = match self.text_indent {
            TextIndentLength::Length(length) => {
                match resolve_length_percentage(length, font_size, own_line_height, ctx) {
                    crate::resolve::ComputedLengthPercentage::Px(px) => ComputedTextIndent::Px(px),
                    crate::resolve::ComputedLengthPercentage::Percent(percent) => {
                        ComputedTextIndent::Percent(percent)
                    }
                }
            }
            TextIndentLength::Calc(calc) => {
                resolve_text_indent_calc_with_context(calc, font_size, ctx)
            }
        };
        let vertical_logical_size =
            vertical_logical_size.map(|(width, height)| VerticalLogicalSize {
                width: resolve_size_length_percentage_or_auto(
                    width,
                    font_size,
                    own_line_height,
                    ctx,
                ),
                height: resolve_size_length_percentage_or_auto(
                    height,
                    font_size,
                    own_line_height,
                    ctx,
                ),
            });
        let min_width =
            resolve_size_length_percentage_or_auto(self.min_width, font_size, own_line_height, ctx);
        let min_height = resolve_size_length_percentage_or_auto(
            self.min_height,
            font_size,
            own_line_height,
            ctx,
        );
        // `min-block-size` and the minimum size on its axis share one computed
        // value, so the one later in cascade order wins. The logical value is
        // kept only while it does, for layout to tell the two apart.
        let logical_min = self.min_block_size.map(|value| {
            resolve_size_length_percentage_or_auto(value, font_size, own_line_height, ctx)
        });
        let precedence = self.size_precedence;
        let vertical = self.writing_mode.is_vertical();
        let physical_min_rank = if vertical {
            precedence.min_width
        } else {
            precedence.min_height
        };
        let logical_min_wins = logical_size_wins(
            physical_min_rank,
            logical_min.is_some(),
            precedence.min_block_size,
        );
        // A logical winner that was invalid at computed-value time computes to
        // the initial `auto`.
        let shared_min = |physical| {
            if logical_min_wins {
                logical_min
                    .clone()
                    .unwrap_or(ComputedLengthPercentageOrAuto::Auto)
            } else {
                physical
            }
        };
        let (min_width, min_height) = if vertical {
            (shared_min(min_width), min_height)
        } else {
            (min_width, shared_min(min_height))
        };
        let logical_min = logical_min.filter(|_| logical_min_wins);
        // CSS2 §9.7: same-node coupling forces the computed `display` value to depend on the
        // cascaded `float` value. See the `resolve_display_for_float` docs; this happens in
        // phase 3 like overflow cross-axis coupling. A blockified element computes as a float.
        let display = box_display(self.display, self.float, self.blockified);
        // A `display: contents` element has no box to be a multicol container.
        let generates_box = !matches!(display, DisplayValue::Contents | DisplayValue::None);
        let orthogonal_root = orthogonal_multicol_root(
            self.inside_multicol,
            self.parent_horizontal_block_children,
            self.writing_mode,
            display,
        );
        let multicol_flow = (self.inside_multicol && !orthogonal_root)
            || (generates_box
                && (matches!(self.column_count, ColumnCountValue::Count(count) if count > 0)
                    || matches!(column_width, crate::resolve::ComputedColumnWidth::Px(width) if width > 0.0)
                    // A column height makes columns too (CSS Multi-column
                    // Layout 2 §3.2), as in Chromium.
                    || matches!(column_height, crate::resolve::ComputedColumnWidth::Px(_))));
        // Table boxes and horizontal multicol flows place their children on
        // horizontal axes. A vertical multicol flow places them in columns
        // across its own block axis, and a flex or grid container lays them
        // out on the axes of its own writing mode. A boxless element's
        // children are placed in its parent's box instead.
        let horizontal_children = if generates_box {
            (multicol_flow && !self.writing_mode.is_vertical()) || is_table_box(display)
        } else {
            self.parent_horizontal_children
        };
        let horizontal_block_children = if generates_box {
            !self.writing_mode.is_vertical() && !is_table_box(display)
        } else {
            self.parent_horizontal_block_children
        };
        // `writing-mode` does not apply to a ruby annotation container, so its
        // annotations follow the writing mode of the ruby around it.
        let ruby_writing_mode = if display == DisplayValue::RubyTextContainer {
            self.parent_ruby_writing_mode
        } else {
            self.writing_mode
        };
        let mut running_templates = std::mem::take(&mut self.running_templates);
        // CSS Backgrounds and Borders 3 §2.1: one layer per `background-image` item, the
        // other per-layer lists repeated or truncated to that length. Lengths in sizes,
        // positions and gradients are absolutized against this node's font_size /
        // own_line_height; percentages and angles pass through (see the
        // `resolve_background_image` docs).
        let (background_layers, background_lists) = computed_background_layers(
            &BackgroundLists {
                image: self.background_image.as_deref(),
                position_x: self.background_position_x.as_deref(),
                position_y: self.background_position_y.as_deref(),
                size: self.background_size.as_deref(),
                repeat: self.background_repeat.as_deref(),
                attachment: self.background_attachment.as_deref(),
                origin: self.background_origin.as_deref(),
                clip: self.background_clip.as_deref(),
                blend_mode: self.background_blend_mode.as_deref(),
            },
            font_size,
            own_line_height,
            ctx,
        );
        // CSS Masking 1 §7: one mask layer per `mask-image` item, made as
        // background layers are.
        let (mask_layers, mask_lists) = computed_mask_layers(
            &MaskLists {
                image: self.mask_image.as_deref(),
                position: self.mask_position.as_deref(),
                size: self.mask_size.as_deref(),
                repeat: self.mask_repeat.as_deref(),
                origin: self.mask_origin.as_deref(),
                clip: self.mask_clip.as_deref(),
                composite: self.mask_composite.as_deref(),
                mode: self.mask_mode.as_deref(),
            },
            font_size,
            own_line_height,
            ctx,
        );
        ComputedValues {
            color: self.color,
            color_modern: self.color_modern,
            background_color: self
                .background_color_expression
                .as_ref()
                .and_then(|source| crate::property::resolve_contextual_color(source, self.color))
                .unwrap_or(self.background_color),
            background_color_expression: self.background_color_expression,
            font_family: self.font_family,
            font_size,
            font_size_keyword: self.font_size_keyword,
            font_size_keyword_basis: font_size,
            font_weight: self.font_weight,
            line_height,
            normal_line_height,
            display: running_display(&mut running_templates, display),
            list_style_type: self.list_style_type,
            list_style_position: self.list_style_position,
            list_style_image: self.list_style_image,
            counter_reset: self.counter_reset,
            counter_increment: self.counter_increment,
            counter_set: self.counter_set,
            content: self.content,
            string_set: self.string_set,
            running_templates,
            position: self.position,
            // The caller has already resolved match-parent (see function docs).
            text_align,
            // CSS Text 3 §8.2.1: inherited keyword, no relative resolution.
            hanging_punctuation: self.hanging_punctuation,
            // CSS Text 4: inherited keyword/flag set, no relative resolution.
            text_autospace: self.text_autospace,
            // CSS Text 4: inherited keyword combination; no resolution required.
            word_space_transform: self.word_space_transform,
            // CSS Text 4: inherited keyword; computed value is specified value.
            text_spacing_trim: self.text_spacing_trim,
            // Pass this keyword through; no resolution needed.
            text_justify: self.text_justify,
            text_align_last: self.text_align_last,
            // The computed value is the specified value (see `Direction` docs). Pass through this
            // node's winner unchanged; no relative resolution.
            direction: self.direction,
            // Normalize `vertical-rl`, `vertical-lr`, `sideways-rl`, and `sideways-lr` to
            // `HorizontalTb` in the renderer-facing writing_mode field. Retain the CSSOM computed
            // keyword separately in cssom_writing_mode; this fallback affects layout only.
            writing_mode: resolve_writing_mode(self.writing_mode),
            cssom_writing_mode: self.writing_mode,
            ruby_position: self.ruby_position,
            // `text-indent` — same absolutization shape as `padding` (`%` is
            // passed through, `em`/`rem`/`pt`/etc. resolve against the own
            // `font_size`/`own_line_height` basis established above), but
            // this field is **inherited** — a child with no winner of its
            // own gets this value from `Self::inherit_from`'s
            // `lift_text_indent(parent.text_indent)` seed instead of
            // resetting to the initial `0` (`Self::padding` is
            // non-inherited and always resets, `Self::text_align` sibling
            // comment above shows the inherited counterpart pattern).
            text_indent,
            // Flags pass through untouched (no absolutization needed).
            text_indent_hanging: self.text_indent_hanging,
            text_indent_each_line: self.text_indent_each_line,
            padding: self
                .padding
                .map(|l| crate::resolve::resolve_padding(&l, font_size, own_line_height, ctx)),
            // Although `margin` shares a type with `width` and `height`, it has a different
            // fallback when `Lh` / `Rlh` cannot be resolved (see Finding A in the
            // `resolve_margin_length_or_auto` docs).
            margin: self
                .margin
                .map(|l| resolve_margin_length_or_auto(l, font_size, own_line_height, ctx)),
            border: Sides {
                top: resolve_border_with_width_provenance(
                    self.border.top,
                    font_size,
                    own_line_height,
                    self.border_width_is_computed[0],
                    ctx,
                ),
                right: resolve_border_with_width_provenance(
                    self.border.right,
                    font_size,
                    own_line_height,
                    self.border_width_is_computed[1],
                    ctx,
                ),
                bottom: resolve_border_with_width_provenance(
                    self.border.bottom,
                    font_size,
                    own_line_height,
                    self.border_width_is_computed[2],
                    ctx,
                ),
                left: resolve_border_with_width_provenance(
                    self.border.left,
                    font_size,
                    own_line_height,
                    self.border_width_is_computed[3],
                    ctx,
                ),
            },
            border_radius: {
                let mut radius =
                    resolve_border_radius(self.border_radius, font_size, own_line_height, ctx);
                radius.shape = self.corner_shape.map(CornerShape::computed);
                radius
            },
            box_shadow: if self.box_shadow.is_empty() {
                empty_computed_box_shadow_list()
            } else {
                Arc::new(
                    self.box_shadow
                        .iter()
                        .map(|item| resolve_box_shadow_item(*item, font_size, own_line_height, ctx))
                        .collect::<Vec<ComputedBoxShadowItem>>(),
                )
            },
            outline: resolve_outline(self.outline, font_size, own_line_height, ctx),
            outline_offset: resolve_length(self.outline_offset, font_size, own_line_height, ctx),
            overflow_clip_margin: crate::resolve::ComputedOverflowClipMargin {
                visual_box: self.overflow_clip_margin.visual_box,
                offset: resolve_length(
                    self.overflow_clip_margin.offset,
                    font_size,
                    own_line_height,
                    ctx,
                ),
            },
            width: resolve_size_length_percentage_or_auto(
                self.width,
                font_size,
                own_line_height,
                ctx,
            ),
            height: resolve_size_length_percentage_or_auto(
                self.height,
                font_size,
                own_line_height,
                ctx,
            ),
            max_width: resolve_size_length_percentage_or_auto(
                self.max_width,
                font_size,
                own_line_height,
                ctx,
            ),
            max_height: resolve_size_length_percentage_or_auto(
                self.max_height,
                font_size,
                own_line_height,
                ctx,
            ),
            min_width,
            min_height,
            min_block_size: logical_min,
            vertical_logical_size,
            top: resolve_length_percentage_or_auto(self.top, font_size, own_line_height, ctx),
            right: resolve_length_percentage_or_auto(self.right, font_size, own_line_height, ctx),
            bottom: resolve_length_percentage_or_auto(self.bottom, font_size, own_line_height, ctx),
            left: resolve_length_percentage_or_auto(self.left, font_size, own_line_height, ctx),
            box_sizing: self.box_sizing,
            background_layers,
            background_lists,
            border_image: ComputedBorderImage {
                source: resolve_background_image(
                    self.border_image_source,
                    font_size,
                    own_line_height,
                    ctx,
                ),
                slice: self.border_image_slice,
                width: self.border_image_width.map(|side| match side {
                    BorderImageWidthSide::LengthPercentage(length) => {
                        BorderImageWidthSide::LengthPercentage(
                            resolve_non_negative_length_percentage_or_calc(
                                length,
                                font_size,
                                own_line_height,
                                ctx,
                            ),
                        )
                    }
                    BorderImageWidthSide::Number(number) => BorderImageWidthSide::Number(number),
                    BorderImageWidthSide::Auto => BorderImageWidthSide::Auto,
                }),
                outset: self.border_image_outset.map(|side| match side {
                    BorderImageOutsetSide::Length(length) => BorderImageOutsetSide::Length(
                        resolve_length(length, font_size, own_line_height, ctx).px(),
                    ),
                    BorderImageOutsetSide::Number(number) => BorderImageOutsetSide::Number(number),
                }),
                repeat: self.border_image_repeat,
            },
            // CSS Images Module Level 3 §5.1: the computed value is the specified keyword with no
            // lengths, like background_repeat.
            object_fit: self.object_fit,
            transform_origin: resolve_css_position(
                self.transform_origin,
                font_size,
                own_line_height,
                ctx,
            ),
            transform_origin_z: crate::resolve::resolve_length(
                self.transform_origin_z,
                font_size,
                own_line_height,
                ctx,
            ),
            transform_box: self.transform_box,
            // The image of a shape absolutizes as `mask-image` does, and the
            // lengths of a basic shape and of `shape-margin` as other
            // `<length-percentage>` values do.
            shape_outside: match self.shape_outside {
                ShapeOutside::Image(image) => ShapeOutside::Image(resolve_background_image(
                    image,
                    font_size,
                    own_line_height,
                    ctx,
                )),
                ShapeOutside::Shape { shape, reference } => ShapeOutside::Shape {
                    shape: Box::new(crate::resolve::resolve_basic_shape(
                        *shape,
                        font_size,
                        own_line_height,
                        ctx,
                    )),
                    reference,
                },
                other => other,
            },
            shape_margin: match crate::resolve::resolve_length_percentage(
                self.shape_margin,
                font_size,
                own_line_height,
                ctx,
            ) {
                crate::resolve::ComputedLengthPercentage::Px(v) => crate::Length::Px(v),
                crate::resolve::ComputedLengthPercentage::Percent(p) => crate::Length::Percent(p),
            },
            shape_image_threshold: self.shape_image_threshold,
            text_box_trim: self.text_box_trim,
            text_box_edge: self.text_box_edge,
            // CSS Images Module Level 3 §5.2: this contains `<length-percentage>`, so absolutize
            // it like background_position using the same resolve_css_position function.
            object_position: resolve_css_position(
                self.object_position,
                font_size,
                own_line_height,
                ctx,
            ),
            // CSS Overflow 3 §3.1 cross-axis computed-value coupling
            // — same-node sibling dependency, resolved
            // here (phase 3) once both `overflow-x`/`overflow-y` winners are
            // known, mirroring the `border-*-style` -> `border-*-width` gate
            // a few fields up (`resolve_border`). See `resolve_overflow` doc.
            overflow: resolve_overflow(self.overflow),
            // The computed value is the specified keyword(s) or color; no relative resolution is
            // needed because these carry no lengths (see the TextDecorationLine,
            // TextDecorationStyle, and TextDecorationColor docs).
            text_decoration_line: self.text_decoration_line,
            text_decoration_style: self.text_decoration_style,
            text_decoration_color: self.text_decoration_color,
            text_decoration_thickness: resolve_text_decoration_thickness(
                self.text_decoration_thickness,
                font_size,
                own_line_height,
                ctx,
            ),
            // CSS Text Decoration 4: inherited keyword; no resolution required.
            text_decoration_skip_ink: self.text_decoration_skip_ink,
            // CSS Text Decoration 4: inherited keyword set; no resolution required.
            text_decoration_skip_spaces: self.text_decoration_skip_spaces,
            text_decoration_inset: resolve_text_decoration_inset(
                self.text_decoration_inset,
                font_size,
                own_line_height,
                ctx,
            ),
            text_underline_offset: resolve_text_underline_offset(
                self.text_underline_offset,
                font_size,
                own_line_height,
                ctx,
            ),
            text_underline_position: self.text_underline_position,
            text_emphasis_position: self.text_emphasis_position,
            // CSS Text Decoration 3 §3.1 resolves a fill-only mark against
            // typographic writing mode. Use the raw specified mode here,
            // before the renderer-facing computed mode is normalized.
            text_emphasis_style: match &self.text_emphasis_style {
                TextEmphasisStyle::DefaultShape { fill } => TextEmphasisStyle::Shape {
                    fill: *fill,
                    shape: if self.writing_mode.is_vertical() {
                        TextEmphasisShape::Sesame
                    } else {
                        TextEmphasisShape::Circle
                    },
                },
                style => style.clone(),
            },
            text_emphasis_color: self.text_emphasis_color,
            // The six keywords (`baseline`, `sub`, `super`, `middle`, `text-top`, `text-bottom`)
            // are already computed values. Absolutize VerticalAlign::Length and
            // VerticalAlign::Calc against this node's font_size / own_line_height (see
            // resolve_vertical_align); with `line-height: normal`, the percentage term is treated
            // as `0px`.
            vertical_align: resolve_vertical_align(
                self.vertical_align,
                font_size,
                own_line_height,
                ctx,
            ),
            // The computed value is the specified keyword (see FontStyle docs). No relative
            // resolution is needed because angle-bearing variants are unreachable within this
            // crate. Pass through this node's winner.
            font_style: self.font_style,
            font_kerning: self.font_kerning,
            // Computed value is the specified keyword; no relative resolution.
            font_optical_sizing: self.font_optical_sizing,
            // Computed value is the specified keyword; no rendering behavior.
            font_variant_emoji: self.font_variant_emoji,
            // Computed value is the specified string or keyword; no font selection.
            font_language_override: self.font_language_override.clone(),
            // Computed value is the specified keyword; no shaping behavior.
            font_variant_ligatures: self.font_variant_ligatures,
            font_synthesis: self.font_synthesis,
            font_variant_position: self.font_variant_position,
            font_palette: self.font_palette.clone(),
            font_variant_numeric: self.font_variant_numeric,
            font_variant_east_asian: self.font_variant_east_asian,
            // An inherited list is already in computed order, which the list
            // records, so it passes through shared without a walk over it.
            font_variation_settings: self.font_variation_settings.canonicalized(),
            font_feature_settings: self.font_feature_settings.canonicalized(),
            // The computed value is the specified keyword (see FontVariantCaps docs); with no
            // lengths, no relative resolution is needed. Pass through this node's winner.
            font_variant_caps: self.font_variant_caps,
            // The computed value is the specified keyword (see TextTransform docs); with no
            // lengths, no relative resolution is needed. Pass through this node's winner.
            text_transform: self.text_transform,
            // The computed value is the specified keyword (see TextCombineUpright docs).
            text_combine_upright: self.text_combine_upright,
            // The computed value is the specified keyword (see TextOrientation docs).
            text_orientation: self.text_orientation,
            // The computed value is the specified value (see UnicodeBidi docs).
            unicode_bidi: self.unicode_bidi,
            // The computed value is the specified keyword (see Visibility docs); with no lengths,
            // no relative resolution is needed. Pass through this node's winner.
            visibility: self.visibility,
            image_rendering: self.image_rendering,
            // The computed value is the specified value (see ZIndexValue docs); with no lengths,
            // no relative resolution is needed. Pass through this node's winner.
            z_index: self.z_index,
            // The computed value is the specified keyword (see WordBreak docs); with no lengths,
            // no relative resolution is needed. Pass through this node's winner.
            word_break: self.word_break,
            // computed value = specified keyword (`LineBreak` doc).
            line_break: self.line_break,
            // The computed value is the specified keyword (see OverflowWrap docs); with no
            // lengths, no relative resolution is needed. Pass through this node's winner. The
            // legacy `word-wrap` alias maps here too.
            overflow_wrap: self.overflow_wrap,
            // `1lh` in letter-spacing and word-spacing uses own_line_height like any box property
            // (CSS Text 3 §7.2 / §7.1 special-cases only the conversion of `normal` to `0`).
            letter_spacing,
            letter_spacing_computed,
            word_spacing,
            word_spacing_computed,
            // `1lh` in tab-size uses own_line_height like any box property (CSS Text Module Level
            // 3 §4.2 specifies no special line-height reference).
            tab_size: resolve_tab_size(self.tab_size, font_size, own_line_height, ctx),
            // The computed value is the specified keyword (see BreakBetween docs); with no
            // lengths, no relative resolution is needed. Pass through this node's winner.
            break_before: self.break_before,
            break_after: self.break_after,
            // The computed value is the specified keyword (see BreakInside docs); likewise, no
            // relative resolution is needed.
            break_inside: self.break_inside,
            // The computed values are the specified values (see FloatValue / ClearValue docs); no
            // lengths need resolution. Pass through this node's winners.
            // resolve_display_for_float handles their effect on display in the display assignment
            // above.
            float: self.float,
            clear: self.clear,
            // The computed value is the specified keyword (see WhiteSpace docs); with no lengths,
            // no relative resolution is needed. Pass through this node's winner.
            white_space: self.white_space,
            // CSS Text 4 white-space-collapse computes to the specified keyword.
            white_space_collapse: self.white_space_collapse,
            text_wrap: self.text_wrap,
            text_wrap_style: self.text_wrap_style,
            effective_white_space_collapse: self.effective_white_space_collapse,
            effective_text_wrap_mode: self.effective_text_wrap_mode,
            // The computed value is the specified keyword (see Hyphens docs); with no lengths, no
            // relative resolution is needed. Pass through this node's winner.
            hyphens: self.hyphens,
            // CSS Text 4 defines an inherited `auto | <string>` computed value.
            hyphenate_character: self.hyphenate_character.clone(),
            // This integer/`auto` triple is already in computed form.
            hyphenate_limit_chars: self.hyphenate_limit_chars,
            // The computed values are the specified keywords (see FlexDirectionValue /
            // FlexWrapValue docs); no lengths need resolution. Pass through this node's winners.
            flex_direction: self.flex_direction,
            flex_wrap: self.flex_wrap,
            // The computed value is the specified number (CSS Flexible Box Layout Module Level 1
            // §7.2.1/§7.2.2); `<number>` needs no absolutization. Pass through this node's
            // winners.
            flex_grow: self.flex_grow,
            flex_shrink: self.flex_shrink,
            // Absolutize flex-basis like width / height (see resolve_flex_basis docs).
            flex_basis: resolve_flex_basis(self.flex_basis, font_size, own_line_height, ctx),
            // The computed value is the specified integer (CSS Flexible Box Layout Module Level 1
            // §4.2); `<integer>` needs no absolutization. Pass through this node's winner.
            order: self.order,
            // The computed values are the specified keywords (see ContentAlignmentValue /
            // SelfAlignmentValue / AlignSelfValue docs); with no lengths, no relative resolution
            // is needed.
            justify_content: self.justify_content,
            align_content: self.align_content,
            align_items: self.align_items,
            align_self: self.align_self,
            // Absolutize row-gap and column-gap similarly to padding, but retain the `normal`
            // keyword (see resolve_length_percentage_or_normal docs).
            row_gap: resolve_length_percentage_or_normal(
                self.row_gap,
                font_size,
                own_line_height,
                ctx,
            ),
            column_gap: resolve_length_percentage_or_normal(
                self.column_gap,
                font_size,
                own_line_height,
                ctx,
            ),
            contain_intrinsic_width: resolve_contain_intrinsic_size(
                self.contain_intrinsic_width,
                font_size,
                own_line_height,
                ctx,
            ),
            contain_intrinsic_height: resolve_contain_intrinsic_size(
                self.contain_intrinsic_height,
                font_size,
                own_line_height,
                ctx,
            ),
            // The computed value is the specified value (see ComputedValues::quotes docs); it has
            // no lengths to resolve. Pass through this node's winner or its inherited value.
            quotes: self.quotes,
            quotes_auto: self.quotes_auto,
            // `text-shadow` — each item's 3 lengths absolutized against this
            // node's own `font_size`/`own_line_height` basis
            // (`resolve_text_shadow_item`), `<color>` passed through
            // unchanged (no length). Empty list (`none`) reuses the shared
            // computed-layer empty Arc slot rather than allocating.
            text_shadow: match self.text_shadow {
                SpecifiedTextShadow::Inherited(computed) => computed,
                SpecifiedTextShadow::Specified(shadows) if shadows.is_empty() => {
                    empty_computed_text_shadow_list()
                }
                SpecifiedTextShadow::Specified(shadows) => Arc::new(
                    shadows
                        .iter()
                        .map(|item| {
                            resolve_text_shadow_item(*item, font_size, own_line_height, ctx)
                        })
                        .collect(),
                ),
            },
            // Absolutize `<length-percentage>` in the entire track list of grid-template-columns
            // and grid-template-rows (see resolve_grid_template_tracks docs).
            grid_template_columns: resolve_grid_template_tracks(
                self.grid_template_columns,
                font_size,
                own_line_height,
                ctx,
            ),
            grid_template_rows: resolve_grid_template_tracks(
                self.grid_template_rows,
                font_size,
                own_line_height,
                ctx,
            ),
            // The computed value is the specified value (see GridTemplateAreasValue docs). The
            // spec calls it a "list of string values", with no `<length-percentage>` to
            // absolutize as in track sizing. Pass through this node's winner.
            grid_template_areas: self.grid_template_areas,
            // Apply the same track-size absolutization to grid-auto-columns / -rows as to
            // grid_template_columns. The initial `auto` list has nothing to absolutize, so a
            // node without a declaration shares the computed initial list.
            grid_auto_columns: resolve_auto_tracks(
                &self.grid_auto_columns,
                font_size,
                own_line_height,
                ctx,
            ),
            grid_auto_rows: resolve_auto_tracks(
                &self.grid_auto_rows,
                font_size,
                own_line_height,
                ctx,
            ),
            // The computed values are the specified keywords (see GridAutoFlowValue /
            // GridLineValue docs); with no lengths, no relative resolution is needed. Pass
            // through this node's winners.
            grid_auto_flow: self.grid_auto_flow,
            grid_row_start: self.grid_row_start,
            grid_row_end: self.grid_row_end,
            grid_column_start: self.grid_column_start,
            grid_column_end: self.grid_column_end,
            // The computed values are the specified keywords (see SelfAlignmentValue /
            // AlignSelfValue docs); no lengths need resolution.
            justify_items: self.justify_items,
            justify_self: self.justify_self,
            // The computed value is the specified integer (CSS Fragmentation Module Level 3
            // §3.3); with no lengths, no relative resolution is needed. Pass through this node's
            // winner or inherited value.
            orphans: self.orphans,
            widows: self.widows,
            // CSS Color 4 §3.3: "Opacity values outside the range `[0, 1]`
            // are not invalid, and are preserved in specified values, but
            // are clamped to the range `[0, 1]` in computed values." — the
            // one place this crate performs that clamp (`ComputedValues::opacity`
            // doc's "specified preserves, computed clamps" note). `f32::clamp`
            // correctly maps the `+Inf`/`-Inf` a huge literal (`opacity:
            // 1e40`/`opacity: -1e40`) can produce to `1.0`/`0.0` without
            // panicking (only NaN bounds panic, and neither bound here is
            // NaN). When `self` was built through the ordinary parse ->
            // cascade pipeline, `self.opacity` also never carries NaN by
            // the time it reaches here: `property.rs`'s numeric-token
            // acquisition already corrects the one cssparser artifact that
            // could otherwise produce it (a huge-*exponent* literal like
            // `opacity: 0e999`, `property.rs` module doc's "Numeric-token
            // NaN stabilization" section), and `parse_opacity_value`'s
            // `!is_nan()` guard — narrower than `is_finite()` specifically
            // so `+Inf`/`-Inf` still reach this clamp — remains as
            // defense-in-depth on top of that (`parse_opacity_value` doc's
            // "`!is_nan()` guard" section is canonical). But
            // `self.opacity` is a public field on a `pub fn` — a caller
            // that builds a `SpecifiedValues` directly and assigns `NaN`
            // here bypasses that parse-time guard entirely, and
            // `f32::clamp` passes a NaN `self` through unchanged (only a
            // NaN *bound* panics); this arm does not protect against that
            // direct-construction case, only against the pipeline's own
            // out-of-range values.
            opacity: self.opacity.clamp(0.0, 1.0),
            // CSS Compositing and Blending Level 1 §3.4.2: always a keyword; pass through without
            // a phase 3 transform, as for object_fit.
            isolation: self.isolation,
            box_decoration_break: self.box_decoration_break,
            // CSS Compositing and Blending Level 1 §3.4.1: same shape as
            // `isolation` above.
            mix_blend_mode: self.mix_blend_mode,
            contain: self.contain,
            container_type: self.container_type,
            will_change: self.will_change,
            mask_layers,
            mask_lists,
            // CSS Masking Level 1 §5.1: same shape as `mask_image` above
            // (`ClipPath` doc's scope note).
            clip_path: self.clip_path,
            border_shape: self.border_shape,
            initial_letter: self.initial_letter,
            // CSS Transforms Level 1 §4: its computed value is "as specified, but with lengths
            // made absolute". Absolutize only the length part of `<length-percentage>` in
            // translate(), translateX(), and translateY(); leave the percentage part as Percent.
            // This is the same split as resolve_length_percentage and the same pattern as
            // resolve_css_position for background-position / object-position. Exclude the six
            // `<number>` slots of matrix() (already resolved) and the `<angle>` slots of rotate()
            // and skew() (the spec does not normalize angles; see `crate::property::Angle` docs).
            // CSS Transforms Level 2 §6: the transformation matrix multiplies, in order,
            // translate, rotate, scale and then transform. The used list therefore starts with
            // one function for each individual property that is not `none`, followed by the
            // `transform` list; `ComputedValues::own_transform` gives back the list that
            // `transform` alone computes to.
            // CSS Motion Path 1 §4: the offset transform comes after `scale` and before
            // `transform`; `ComputedTransformFunction::OffsetPath` marks where.
            transform: {
                let individual = [self.translate, self.rotate, self.scale];
                let motion = self.offset_path != OffsetPath::None;
                if self.transform.is_empty() && individual.iter().all(Option::is_none) && !motion {
                    crate::resolve::empty_computed_transform_list()
                } else {
                    let resolve =
                        |f| resolve_transform_function(f, font_size, own_line_height, ctx);
                    Arc::new(
                        individual
                            .into_iter()
                            .flatten()
                            .map(resolve)
                            .chain(motion.then_some(ComputedTransformFunction::OffsetPath))
                            .chain(self.transform.iter().copied().map(resolve))
                            .collect(),
                    )
                }
            },
            offset_path: self.offset_path,
            offset_distance: resolve_length_percentage_or_calc(
                self.offset_distance,
                font_size,
                own_line_height,
                ctx,
            ),
            offset_position: match self.offset_position {
                OffsetPosition::Normal => ComputedOffsetPosition::Normal,
                OffsetPosition::Auto => ComputedOffsetPosition::Auto,
                OffsetPosition::Position(position) => ComputedOffsetPosition::Position(
                    resolve_css_position(position, font_size, own_line_height, ctx),
                ),
            },
            offset_anchor: match self.offset_anchor {
                OffsetAnchor::Auto => ComputedOffsetAnchor::Auto,
                OffsetAnchor::Position(position) => ComputedOffsetAnchor::Position(
                    resolve_css_position(position, font_size, own_line_height, ctx),
                ),
            },
            offset_rotate: self.offset_rotate,
            translate: self
                .translate
                .map(|f| resolve_transform_function(f, font_size, own_line_height, ctx)),
            rotate: self
                .rotate
                .map(|f| resolve_transform_function(f, font_size, own_line_height, ctx)),
            scale: self
                .scale
                .map(|f| resolve_transform_function(f, font_size, own_line_height, ctx)),
            // CSS Filter Effects Level 1 §5: unlike transform above, its computed value is
            // plainly "as specified", so the spec requires no absolutization here (see the "Range
            // restriction is reject, not clamp" section of the FilterFunction docs for this same
            // "as specified" fact in another context). Pass through unchanged.
            filter: self.filter,
            // As specified, like `filter` (Filter Effects 2 §3).
            backdrop_filter: self.backdrop_filter,
            // The computed value is the specified keyword (see TableLayoutValue docs); no lengths
            // need resolution. Pass through this node's winner or the initial value used as its
            // non-inherited seed.
            table_layout: self.table_layout,
            text_overflow: self.text_overflow,
            line_clamp: self.line_clamp,
            webkit_box_orient: self.webkit_box_orient,
            gap_rules: crate::computed::ComputedGapRules {
                row_rule: resolve_gap_rule(
                    gap_rule_width_basis(
                        self.gap_rules.row_rule,
                        self.gap_rules.lists.as_deref(),
                        1,
                    ),
                    self.gap_rules.row_rule.style,
                    font_size,
                    own_line_height,
                    self.gap_rules.width_is_computed[1],
                    ctx,
                ),
                widths: [
                    (self.column_rule, self.border_width_is_computed[4]),
                    (self.gap_rules.row_rule, self.gap_rules.width_is_computed[1]),
                ]
                .map(|(rule, width_is_computed)| {
                    resolve_gap_rule(
                        Border {
                            style: BorderStyle::Solid,
                            ..rule
                        },
                        BorderStyle::Solid,
                        font_size,
                        own_line_height,
                        width_is_computed,
                        ctx,
                    )
                    .width
                }),
                column_break: self.gap_rules.column_break,
                row_break: self.gap_rules.row_break,
                insets: self.gap_rules.insets.map(|inset| {
                    resolve_length_percentage_or_normal(inset, font_size, own_line_height, ctx)
                }),
                column_visibility: self.gap_rules.column_visibility,
                row_visibility: self.gap_rules.row_visibility,
                overlap: self.gap_rules.overlap,
                lists: self.gap_rules.lists.as_deref().map(|lists| {
                    Arc::new(resolve_gap_rule_lists(
                        lists,
                        self.gap_rules.width_is_computed,
                        font_size,
                        own_line_height,
                        ctx,
                    ))
                }),
            },
            // The computed value is the specified keyword (see BorderCollapseValue docs);
            // likewise, pass through this node's winner or the inherited parent value.
            border_collapse: self.border_collapse,
            // The computed value is two absolute lengths (see BorderSpacingValue docs).
            // Absolutize this node's winner or the lifted inherited value against this node's
            // font reference, as for the Length arm of tab_size.
            border_spacing: resolve_border_spacing(
                self.border_spacing,
                font_size,
                own_line_height,
                ctx,
            ),
            // The computed value is the specified keyword (see CaptionSideValue docs); no lengths
            // need resolution. Pass through this node's winner or inherited parent value.
            caption_side: self.caption_side,
            // The computed value is the specified keyword (see EmptyCellsValue docs); likewise,
            // pass through this node's winner or inherited parent value.
            empty_cells: self.empty_cells,
            // CSS Multi-column Layout 1: non-inherited count and fill pass through;
            // width is absolutized against the element's own font metrics.
            column_count: self.column_count,
            column_fill: self.column_fill,
            text_group_align: self.text_group_align,
            column_span: self.column_span,
            aspect_ratio: self.aspect_ratio,
            column_rule: resolve_gap_rule(
                gap_rule_width_basis(self.column_rule, self.gap_rules.lists.as_deref(), 0),
                self.column_rule.style,
                font_size,
                own_line_height,
                self.border_width_is_computed[4],
                ctx,
            ),
            column_width,
            column_height,
            column_wrap: self.column_wrap,
            multicol_flow,
            height_keyword: self.height_keyword,
            horizontal_children,
            horizontal_block_children,
            ruby_writing_mode,
            custom_properties: crate::computed::empty_custom_properties(),
            local_custom_properties: crate::computed::empty_custom_properties(),
        }
    }
}

/// The specified initial `border-*` value for one side.
///
/// CSS Backgrounds 3 defines width as `medium` (§3.3, "Line Thickness: the
/// border-width properties", <https://www.w3.org/TR/css-backgrounds-3/#border-width>).
/// The normative text says, "The thin, medium, and thick keywords are
/// equivalent to 1px, 3px, and 5px, respectively." Style is `none` (§3.2,
/// "Line Patterns: the border-style properties",
/// <https://www.w3.org/TR/css-backgrounds-3/#border-style>); color is
/// `currentcolor` (§3.1, "Line Colors: the border-color properties",
/// <https://www.w3.org/TR/css-backgrounds-3/#border-color>).
///
/// **The computed initial value differs**: with style `none`, gating in
/// [`crate::resolve::resolve_border`] reduces the width to 0px (see
/// [`ComputedValues::initial`]).
///
/// This is `pub(crate)` because phase 3 of the page path
/// ([`crate::page::cascade_page`]) reads `.style` as the gating reference
/// when `border-*-style` is **undeclared**. CSS Paged Media 3 §6, "Page
/// Properties" (<https://www.w3.org/TR/css-page-3/#page-properties>), says
/// "both the page context and the margin context have a computed value for
/// every property". An undeclared property therefore uses its initial
/// computed value. Since `border-*-style` is non-inherited, this is the sole
/// source, rather than a value inherited from a parent. Sharing this constant
/// avoids duplicating the literal rule "initial border-style is `none`" in
/// page.rs. The width `3.0` comes from
/// [`crate::property::BORDER_WIDTH_MEDIUM_PX`], not another literal; see that
/// constant's docs for the single-source rationale.
pub(crate) const INITIAL_BORDER: Border = Border {
    width: Length::Px(BORDER_WIDTH_MEDIUM_PX),
    style: BorderStyle::None,
    color: BorderColor::CurrentColor,
};

/// The computed `display` of an element with `position: running(<name>)`.
///
/// CSS GCPM 3 §1.2.1 <https://www.w3.org/TR/css-gcpm-3/#running-syntax>:
/// "The element is removed from the normal flow, and is available to place
/// in a page margin box using `element()`." The element therefore generates
/// no box where it stands, and the display it would have had is recorded on
/// its template for the margin-box layout. Elements without a running
/// template keep `display`.
fn running_display(templates: &mut [RunningTemplate], display: DisplayValue) -> DisplayValue {
    if templates.is_empty() {
        return display;
    }
    for template in templates.iter_mut() {
        template.display = display;
    }
    DisplayValue::None
}

/// The computed `grid-auto-columns` / `grid-auto-rows` list: the shared
/// initial list for the initial value, which needs no absolutization,
/// otherwise a resolved copy of `tracks`.
fn resolve_auto_tracks(
    tracks: &Arc<Vec<GridTrackSize>>,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> Arc<Vec<crate::resolve::ComputedGridTrackSize>> {
    if Arc::ptr_eq(tracks, &initial_grid_auto_track_list()) {
        crate::resolve::initial_computed_grid_auto_track_list()
    } else {
        resolve_grid_auto_track_list(tracks, font_size, own_line_height, ctx)
    }
}

/// Borrowed specified per-layer background lists; `None` is a property's
/// initial single-layer list.
pub(crate) struct BackgroundLists<'a> {
    pub(crate) image: Option<&'a [BackgroundImage]>,
    pub(crate) position_x: Option<&'a [CssPositionOffset]>,
    pub(crate) position_y: Option<&'a [CssPositionOffset]>,
    pub(crate) size: Option<&'a [BackgroundSize]>,
    pub(crate) repeat: Option<&'a [BackgroundRepeat]>,
    pub(crate) attachment: Option<&'a [BackgroundAttachment]>,
    pub(crate) origin: Option<&'a [VisualBox]>,
    pub(crate) clip: Option<&'a [VisualBox]>,
    pub(crate) blend_mode: Option<&'a [MixBlendMode]>,
}

/// Whether an element with the computed `display` and computed `parent` is
/// a ruby annotation of a horizontal inter-character ruby, so that its
/// computed `writing-mode` is `vertical-rl` whatever it declares (CSS Ruby 1
/// §4.1, `inter-character`). The annotation container itself keeps its
/// writing mode.
///
/// `ruby-position` applies to annotation containers. An annotation reads
/// its explicit container's value from its parent; an annotation directly
/// in its ruby sits in an anonymous container, which inherits the ruby's
/// value, so the parent's value is the container's either way. The ruby's
/// writing mode comes from [`ComputedValues::ruby_writing_mode`], which an
/// explicit container passes through from the ruby.
pub(crate) fn is_inter_character_annotation(
    display: DisplayValue,
    parent: &ComputedValues,
) -> bool {
    display == DisplayValue::RubyText
        && parent.ruby_position == RubyPosition::InterCharacter
        && !parent.ruby_writing_mode.is_vertical()
}

/// Computes the background layers from the specified per-layer lists (CSS
/// Backgrounds and Borders 3 §2.1): the number of `background-image` items
/// is the number of layers; every other list repeats from its start when
/// it has too few items, and its excess items are unused. With every list
/// at its initial value, or with a result equal to the initial single
/// layer, the shared initial list is returned without allocating.
///
/// The second result holds each list whose item count is not the number of
/// layers, resolved but not cut or repeated, for a CSS-wide keyword to take
/// whole; it is `None` when every list has one item per layer.
pub(crate) fn computed_background_layers(
    lists: &BackgroundLists<'_>,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> (
    Arc<[ComputedBackgroundLayer]>,
    Option<Arc<ComputedBackgroundLists>>,
) {
    if lists.image.is_none()
        && lists.position_x.is_none()
        && lists.position_y.is_none()
        && lists.size.is_none()
        && lists.repeat.is_none()
        && lists.attachment.is_none()
        && lists.origin.is_none()
        && lists.clip.is_none()
        && lists.blend_mode.is_none()
    {
        return (initial_background_layers(), None);
    }
    fn item<T: Clone>(list: Option<&[T]>, index: usize, initial: T) -> T {
        match list {
            Some(list) if !list.is_empty() => list[index % list.len()].clone(),
            _ => initial,
        }
    }
    fn resolved<T, U>(list: Option<&[T]>, resolve: impl Fn(&T) -> U) -> Option<Arc<[U]>> {
        list.map(|list| list.iter().map(resolve).collect())
    }
    let initial = BackgroundLayerSpec::initial();
    let count = lists.image.map_or(1, |images| images.len().max(1));
    let offset = |offset: &CssPositionOffset| {
        resolve_css_position_offset(*offset, font_size, own_line_height, ctx)
    };
    let position_x = resolved(lists.position_x, offset);
    let position_y = resolved(lists.position_y, offset);
    let size = resolved(lists.size, |size| {
        resolve_background_size(size.clone(), font_size, own_line_height, ctx)
    });
    let initial_layer = ComputedBackgroundLayer::initial();
    let layers: Arc<[ComputedBackgroundLayer]> = (0..count)
        .map(|index| {
            let mut layer = initial_layer.clone();
            layer.image = resolve_background_image(
                item(lists.image, index, BackgroundImage::None),
                font_size,
                own_line_height,
                ctx,
            );
            layer.position = ComputedCssPosition {
                horizontal: item(
                    position_x.as_deref(),
                    index,
                    initial_layer.position.horizontal,
                ),
                vertical: item(
                    position_y.as_deref(),
                    index,
                    initial_layer.position.vertical,
                ),
            };
            layer.size = item(size.as_deref(), index, initial_layer.size.clone());
            layer.repeat = item(lists.repeat, index, initial.repeat);
            layer.attachment = item(lists.attachment, index, initial.attachment);
            layer.origin = item(lists.origin, index, initial.origin);
            layer.clip = item(lists.clip, index, initial.clip);
            layer.blend_mode = item(lists.blend_mode, index, MixBlendMode::Normal);
            layer
        })
        .collect();
    let kept = ComputedBackgroundLists {
        position_x: whole(position_x.as_deref(), count),
        position_y: whole(position_y.as_deref(), count),
        size: whole(size.as_deref(), count),
        repeat: whole(lists.repeat, count),
        attachment: whole(lists.attachment, count),
        origin: whole(lists.origin, count),
        clip: whole(lists.clip, count),
        blend_mode: whole(lists.blend_mode, count),
    };
    let kept = (kept != ComputedBackgroundLists::default()).then(|| Arc::new(kept));
    let shared = initial_background_layers();
    let layers = if *layers == *shared { shared } else { layers };
    (layers, kept)
}

/// The whole of `list` when it outlives the `count` layers made from it: only
/// when a node with another number of images would read it differently from
/// the layers, not when it has one item per layer, one value throughout, or
/// repeats evenly over the layers.
fn whole<T: Clone + PartialEq>(list: Option<&[T]>, count: usize) -> Option<Arc<[T]>> {
    list.filter(|list| {
        let len = list.len();
        len != 0
            && len != count
            && !(len < count && count.is_multiple_of(len))
            && list.windows(2).any(|pair| pair[0] != pair[1])
    })
    .map(Arc::from)
}

/// Borrowed specified mask layer lists; `None` is a property's initial
/// single-layer list.
pub(crate) struct MaskLists<'a> {
    pub(crate) image: Option<&'a [MaskImage]>,
    pub(crate) position: Option<&'a [CssPosition]>,
    pub(crate) size: Option<&'a [BackgroundSize]>,
    pub(crate) repeat: Option<&'a [BackgroundRepeat]>,
    pub(crate) origin: Option<&'a [MaskBox]>,
    pub(crate) clip: Option<&'a [MaskBox]>,
    pub(crate) composite: Option<&'a [MaskComposite]>,
    pub(crate) mode: Option<&'a [MaskMode]>,
}

/// The computed mask layers of `lists` (CSS Masking 1 §7): one per
/// `mask-image` item, every other list repeated from its start or cut to that
/// number, as for background layers. The image, position, size and repeat of
/// each layer are computed as a background layer's.
pub(crate) fn computed_mask_layers(
    lists: &MaskLists<'_>,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> (Arc<[ComputedMaskLayer]>, Option<Arc<ComputedMaskLists>>) {
    if lists.image.is_none()
        && lists.position.is_none()
        && lists.size.is_none()
        && lists.repeat.is_none()
        && lists.origin.is_none()
        && lists.clip.is_none()
        && lists.composite.is_none()
        && lists.mode.is_none()
    {
        return (initial_mask_layers(), None);
    }
    let axis = |pick: fn(&CssPosition) -> CssPositionOffset| {
        lists
            .position
            .map(|list| list.iter().map(pick).collect::<Vec<_>>())
    };
    let position_x = axis(|position| position.horizontal);
    let position_y = axis(|position| position.vertical);
    let (backgrounds, background_lists) = computed_background_layers(
        &BackgroundLists {
            image: lists.image,
            position_x: position_x.as_deref(),
            position_y: position_y.as_deref(),
            size: lists.size,
            repeat: lists.repeat,
            attachment: None,
            origin: None,
            clip: None,
            blend_mode: None,
        },
        font_size,
        own_line_height,
        ctx,
    );
    let initial = ComputedMaskLayer::initial();
    fn item<T: Copy>(list: Option<&[T]>, index: usize, fallback: T) -> T {
        match list {
            Some(list) if !list.is_empty() => list[index % list.len()],
            _ => fallback,
        }
    }
    let layers: Arc<[ComputedMaskLayer]> = backgrounds
        .iter()
        .enumerate()
        .map(|(index, background)| {
            let mut layer = initial.clone();
            layer.image = background.image.clone();
            layer.position = background.position;
            layer.size = background.size.clone();
            layer.repeat = background.repeat;
            layer.origin = item(lists.origin, index, initial.origin);
            layer.clip = item(lists.clip, index, initial.clip);
            layer.composite = item(lists.composite, index, initial.composite);
            layer.mode = item(lists.mode, index, initial.mode);
            layer
        })
        .collect();
    let count = layers.len();
    let position = lists.position.map(|list| {
        list.iter()
            .map(|position| resolve_css_position(*position, font_size, own_line_height, ctx))
            .collect::<Vec<_>>()
    });
    let background_lists = background_lists.as_deref();
    let kept = ComputedMaskLists {
        position: whole(position.as_deref(), count),
        size: background_lists.and_then(|lists| lists.size.clone()),
        repeat: background_lists.and_then(|lists| lists.repeat.clone()),
        origin: whole(lists.origin, count),
        clip: whole(lists.clip, count),
        composite: whole(lists.composite, count),
        mode: whole(lists.mode, count),
    };
    let kept = (kept != ComputedMaskLists::default()).then(|| Arc::new(kept));
    let shared = initial_mask_layers();
    let layers = if *layers == *shared { shared } else { layers };
    (layers, kept)
}

#[cfg(test)]
mod tests;

/// Whether `display` makes a table box, which the table algorithm lays out
/// with its children on horizontal axes in every writing mode.
fn is_table_box(display: DisplayValue) -> bool {
    matches!(
        display,
        DisplayValue::Table
            | DisplayValue::InlineTable
            | DisplayValue::TableRowGroup
            | DisplayValue::TableHeaderGroup
            | DisplayValue::TableFooterGroup
            | DisplayValue::TableRow
            | DisplayValue::TableColumnGroup
            | DisplayValue::TableColumn
            | DisplayValue::TableCell
            | DisplayValue::TableCaption
    )
}

/// `display` as it computes with `float`, or as a float's when `blockified`
/// (CSS 2.1 §9.7).
fn box_display(display: DisplayValue, float: FloatValue, blockified: bool) -> DisplayValue {
    let float = if blockified { FloatValue::Left } else { float };
    resolve_display_for_float(display, float)
}

/// Whether an element in a multicol flow (`inside_multicol`) is the root of
/// an orthogonal flow: a vertical box, not a table box, whose box parent lays
/// its children out in a horizontal block flow
/// (`parent_horizontal_block_children`). The multicol container does not
/// break such a box into columns (CSS Writing Modes 4 section 7.3), so it and
/// its contents lay out on their own axes.
pub(crate) fn orthogonal_multicol_root(
    inside_multicol: bool,
    parent_horizontal_block_children: bool,
    writing_mode: WritingMode,
    display: DisplayValue,
) -> bool {
    inside_multicol
        && parent_horizontal_block_children
        && writing_mode.is_vertical()
        && !matches!(display, DisplayValue::Contents | DisplayValue::None)
        && !is_table_box(display)
}

/// The computed gap rule value lists: their widths absolutized and snapped
/// like the single `column-rule-width`, and their styles and colors as
/// specified.
fn resolve_gap_rule_lists(
    lists: &crate::property::GapRuleLists,
    width_is_computed: [bool; 2],
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
) -> crate::computed::ComputedGapRuleLists {
    use crate::property::GapRuleListItem;
    let width = |width: Length, computed: bool| {
        let px = crate::resolve::resolve_border_width_with_provenance(
            width,
            font_size,
            own_line_height,
            computed,
            ctx,
        )
        .px();
        if ctx.border_width_device_scale.is_none() && px > 0.0 {
            px.floor().max(1.0)
        } else {
            px
        }
    };
    let widths = std::array::from_fn(|axis| {
        lists.widths[axis].as_ref().map(|list| {
            list.iter()
                .map(|item| GapRuleListItem {
                    repeat: item.repeat,
                    values: item
                        .values
                        .iter()
                        .map(|&value| width(value, width_is_computed[axis]))
                        .collect(),
                })
                .collect()
        })
    });
    crate::computed::ComputedGapRuleLists {
        widths,
        styles: lists.styles.clone(),
        colors: lists.colors.clone(),
    }
}

/// A column or row rule computed from `basis`, keeping `style` as
/// specified. Outside raster contexts, which `resolve_border` already
/// snapped to their device scale, a nonzero width is floored to whole
/// pixels, at least one.
fn resolve_gap_rule(
    basis: Border,
    style: BorderStyle,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    width_is_computed: bool,
    ctx: &ResolveContext,
) -> crate::ComputedBorder {
    let mut rule = resolve_border_with_width_provenance(
        basis,
        font_size,
        own_line_height,
        width_is_computed,
        ctx,
    );
    rule.style = style;
    if ctx.border_width_device_scale.is_none() {
        let width = rule.width.px();
        rule.width = ComputedLength(if width > 0.0 {
            width.floor().max(1.0)
        } else {
            0.0
        });
    }
    rule
}

/// The rule of axis `axis` (0 for columns, 1 for rows) whose width is
/// computed: with a list of styles, each gap's style decides whether its
/// rule shows, so the single width is not zeroed by the first style alone.
fn gap_rule_width_basis(
    rule: Border,
    lists: Option<&crate::property::GapRuleLists>,
    axis: usize,
) -> Border {
    if lists.is_some_and(|lists| lists.styles[axis].is_some()) {
        Border {
            style: BorderStyle::Solid,
            ..rule
        }
    } else {
        rule
    }
}
