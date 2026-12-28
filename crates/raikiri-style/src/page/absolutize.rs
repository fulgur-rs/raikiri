//! Phase 3 for the page context: `absolutize_in_page_context` and the
//! per-value helpers it uses to map computed values back into `PropertyValue`.

use std::sync::Arc;

use crate::cascade::{ResolvedAgainstInherited, resolve_relative_font_size};
use crate::property::{
    BackgroundSize, Border, BorderColor, BorderImageOutsetSide, BorderImageWidthSide, BorderRadius,
    BorderStyle, BoxShadowItem, ColumnWidthValue, ColumnsShorthand, CssPosition, CssPositionOffset,
    FlexBasisValue, FlexShorthand, FontShorthand, FontShorthandSize, GapShorthand, GridShorthand,
    GridTemplateTracks, GridTrackSize, Length, LengthOrAuto, LengthOrNormal, LengthPercentageCalc,
    LengthPercentageOrCalc, OffsetAnchor, OffsetPosition, Outline, OutlineColor, OutlineStyle,
    OverflowXY, PaddingValue, PropertyValue, Sides, TextDecorationInset, TextDecorationShorthand,
    TextDecorationThickness, TextIndentLength, TextIndentValue, TextShadowItem, TextShadowLength,
    TextUnderlineOffset, TransformFunction, resolve_overflow,
};
use crate::resolve::{
    ComputedBackgroundSize, ComputedLength, ComputedLengthPercentage,
    ComputedLengthPercentageOrAuto, ComputedTextIndent, ResolveContext, lift_border_spacing,
    lift_flex_basis, lift_grid_auto_track_list, lift_grid_template_tracks,
    lift_length_percentage_or_calc, lift_length_percentage_or_normal, lift_letter_spacing,
    lift_line_height, lift_tab_size, lift_text_indent, lift_word_spacing, resolve_background_size,
    resolve_border_radius, resolve_border_spacing, resolve_border_with_width_provenance,
    resolve_box_shadow_item, resolve_css_position, resolve_flex_basis,
    resolve_grid_auto_track_list, resolve_grid_template_tracks, resolve_length,
    resolve_length_percentage, resolve_length_percentage_or_auto,
    resolve_length_percentage_or_calc, resolve_length_percentage_or_normal, resolve_letter_spacing,
    resolve_line_height, resolve_margin_length_or_auto,
    resolve_non_negative_length_percentage_or_calc, resolve_outline,
    resolve_size_length_percentage_or_auto, resolve_tab_size, resolve_text_indent_calc,
    resolve_text_shadow_item, resolve_vertical_align, resolve_word_spacing,
};

/// Basis for resolving lengths in the page context: the page context's own
/// `font-size`, its own `lh` basis, and the shared [`ResolveContext`].
#[derive(Clone, Copy)]
struct PageLengthBasis<'a> {
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &'a ResolveContext,
}

impl PageLengthBasis<'_> {
    /// `<length-percentage>` → computed, mapped back into the specified-layer
    /// `Length` shape that `PropertyValue` carries (`Px` / `Percent` only —
    /// `Em` / `Rem` / `Pt` are gone after this).
    fn lp(self, specified: Length) -> Length {
        match resolve_length_percentage(specified, self.font_size, self.own_line_height, self.ctx) {
            ComputedLengthPercentage::Px(v) => Length::Px(v),
            ComputedLengthPercentage::Percent(p) => Length::Percent(p),
        }
    }
    /// `<length-percentage [0,∞]>` that may be a mixed `calc()` — same
    /// mapping as [`Self::lp`], with a calc kept as one.
    fn lpc(self, specified: LengthPercentageOrCalc) -> LengthPercentageOrCalc {
        lift_length_percentage_or_calc(resolve_non_negative_length_percentage_or_calc(
            specified,
            self.font_size,
            self.own_line_height,
            self.ctx,
        ))
    }
    /// A `padding-*` side — same mapping as [`Self::lpc`], with a comparison
    /// function kept as one.
    fn padding(self, specified: PaddingValue) -> PaddingValue {
        match crate::resolve::resolve_padding(
            &specified,
            self.font_size,
            self.own_line_height,
            self.ctx,
        ) {
            crate::resolve::ComputedPadding::Linear(value) => {
                PaddingValue::Linear(lift_length_percentage_or_calc(value))
            }
            crate::resolve::ComputedPadding::Math(value) => {
                PaddingValue::Math(crate::property::LengthMath::from_computed(&value))
            }
        }
    }
    /// `<length-percentage>` that may be a mixed `calc()` and may be
    /// negative — same mapping as [`Self::lpc`] without its clamp.
    fn signed_lpc(self, specified: LengthPercentageOrCalc) -> LengthPercentageOrCalc {
        lift_length_percentage_or_calc(resolve_length_percentage_or_calc(
            specified,
            self.font_size,
            self.own_line_height,
            self.ctx,
        ))
    }
    /// `<length-percentage> | auto` — same mapping, `auto` preserved.
    fn lpa(self, specified: LengthOrAuto) -> LengthOrAuto {
        lift_length_percentage_or_auto(resolve_length_percentage_or_auto(
            specified,
            self.font_size,
            self.own_line_height,
            self.ctx,
        ))
    }
    /// `<length-percentage> | auto` for the sizing properties — same mapping
    /// as [`Self::lpa`], routed through
    /// [`resolve_size_length_percentage_or_auto`] so a negative mixed `calc()`
    /// clamps to zero.
    fn size_lpa(self, specified: LengthOrAuto) -> LengthOrAuto {
        lift_length_percentage_or_auto(resolve_size_length_percentage_or_auto(
            specified,
            self.font_size,
            self.own_line_height,
            self.ctx,
        ))
    }
    /// `<length-percentage> | auto` for `margin-*` specifically —
    /// same mapping as [`Self::lpa`] but
    /// routed through [`resolve_margin_length_or_auto`], whose unresolvable-`lh`/
    /// `rlh` fallback is `Px(0.0)` (margin's true spec initial), not `Auto`
    /// (which is `width`/`height`'s initial, and which would trigger real
    /// auto-margin layout behaviour if used here — see that function's doc).
    fn margin_lpa(self, specified: LengthOrAuto) -> LengthOrAuto {
        lift_length_percentage_or_auto(resolve_margin_length_or_auto(
            specified,
            self.font_size,
            self.own_line_height,
            self.ctx,
        ))
    }
    /// `flex-basis: content | <'width'>` — same mapping as [`Self::lpa`], with
    /// `content` preserved as its own keyword (`ComputedFlexBasis::Content`
    /// has no `LengthOrAuto` equivalent, so it maps back to
    /// `FlexBasisValue::Content` directly rather than routing through the
    /// `Auto`/`Px`/`Percent` cases `lpa` shares).
    fn fb(self, specified: FlexBasisValue) -> FlexBasisValue {
        lift_flex_basis(resolve_flex_basis(
            specified,
            self.font_size,
            self.own_line_height,
            self.ctx,
        ))
    }
    /// `background-size: <bg-size>` — same round-trip as [`Self::lpa`], applied
    /// per axis via [`resolve_background_size`]; `cover`/`contain` carry no
    /// length and pass straight through.
    fn background_size(self, specified: BackgroundSize) -> BackgroundSize {
        let lift = lift_length_percentage_or_auto;
        match resolve_background_size(specified, self.font_size, self.own_line_height, self.ctx) {
            ComputedBackgroundSize::Cover => BackgroundSize::Cover,
            ComputedBackgroundSize::Contain => BackgroundSize::Contain,
            ComputedBackgroundSize::Explicit { width, height } => BackgroundSize::Explicit {
                width: lift(width),
                height: lift(height),
            },
        }
    }
    /// `background-position: <position>` — same round-trip as [`Self::lp`],
    /// applied to each edge/offset via [`resolve_css_position`].
    fn css_position(self, specified: CssPosition) -> CssPosition {
        crate::resolve::lift_css_position(resolve_css_position(
            specified,
            self.font_size,
            self.own_line_height,
            self.ctx,
        ))
    }
    /// One axis of `background-position`, with the same round-trip as
    /// [`Self::css_position`].
    fn css_position_offset(self, specified: CssPositionOffset) -> CssPositionOffset {
        crate::resolve::lift_css_position_offset(crate::resolve::resolve_css_position_offset(
            specified,
            self.font_size,
            self.own_line_height,
            self.ctx,
        ))
    }
    /// `row-gap` / `column-gap`: `normal | <length-percentage [0,∞]>` —
    /// same mapping shape as [`Self::lp`], with `normal` preserved (unlike
    /// `letter-spacing`/`word-spacing`'s `lift_length_or_normal`, which
    /// collapses `normal` to a resolved `ComputedLength` — gap's `normal`
    /// stays a keyword at the computed layer, see
    /// [`crate::resolve::ComputedLengthPercentageOrNormal`] doc).
    fn lpn(self, specified: LengthOrNormal) -> LengthOrNormal {
        lift_length_percentage_or_normal(resolve_length_percentage_or_normal(
            specified,
            self.font_size,
            self.own_line_height,
            self.ctx,
        ))
    }
    /// `grid-template-columns` / `grid-template-rows` — round-trips through
    /// [`resolve_grid_template_tracks`] and maps the `Computed*` mirror
    /// types back to the specified-layer shape (`none` preserved as a
    /// keyword, same as [`Self::fb`]'s `Auto`/`Content` handling).
    fn gtt(self, specified: GridTemplateTracks) -> GridTemplateTracks {
        lift_grid_template_tracks(&resolve_grid_template_tracks(
            specified,
            self.font_size,
            self.own_line_height,
            self.ctx,
        ))
    }

    /// Resolves the track lists of a `grid` / `grid-template` value with
    /// [`Self::gtt`]; the named areas hold no lengths.
    fn grid(self, specified: GridShorthand) -> GridShorthand {
        GridShorthand {
            rows: self.gtt(specified.rows),
            columns: self.gtt(specified.columns),
            areas: specified.areas,
        }
    }
    /// `grid-auto-columns` / `grid-auto-rows` — same round-trip shape as
    /// [`Self::gtt`], for the `<track-size>+` (no `none`, no `<line-names>`)
    /// grammar.
    fn gatl(self, specified: &[GridTrackSize]) -> Arc<Vec<GridTrackSize>> {
        lift_grid_auto_track_list(&resolve_grid_auto_track_list(
            specified,
            self.font_size,
            self.own_line_height,
            self.ctx,
        ))
    }
    /// One `border-*` side: absolutize the width and apply the style gate.
    ///
    /// Routed through [`crate::resolve::resolve_border`] rather than re-testing
    /// `none` / `hidden` locally — that function's doc calls itself the single
    /// source of the gate and forbids re-implementing the rule elsewhere.
    fn border(self, specified: Border, width_is_computed: bool) -> Border {
        let computed = resolve_border_with_width_provenance(
            specified,
            self.font_size,
            self.own_line_height,
            width_is_computed,
            self.ctx,
        );
        Border {
            width: Length::Px(computed.width.px()),
            style: computed.style,
            color: computed.color,
        }
    }
    /// A `border-*-width` longhand, gated by the side's computed style.
    ///
    /// `color` is a placeholder — [`crate::resolve::resolve_border`] never reads it, and the
    /// longhand carries no colour. Building the `Border` here (instead of
    /// branching on `style` locally) is what keeps the gate single-sourced.
    fn border_width(self, width: Length, style: BorderStyle, width_is_computed: bool) -> Length {
        self.border(
            Border {
                width,
                style,
                color: BorderColor::CurrentColor,
            },
            width_is_computed,
        )
        .width
    }
    /// An `outline-width` longhand, gated by the winning `outline-style`.
    ///
    /// Routing through [`resolve_outline`] keeps the element and page paths
    /// on the same CSS UI 3 §4.2 computed-value rule: width is zero when the
    /// style is `none` (or the retained-but-parser-rejected `hidden` keyword).
    fn outline_width(self, width: Length, style: OutlineStyle) -> Length {
        Length::Px(
            resolve_outline(
                Outline {
                    width,
                    style,
                    color: OutlineColor::Invert,
                },
                self.font_size,
                self.own_line_height,
                self.ctx,
            )
            .width()
            .px(),
        )
    }
    /// One `text-shadow` item: resolve all three lengths through the same
    /// computed-value helper used by element styles, then store the absolute
    /// pixel values back in the page's specified-value bag. This also applies
    /// the calculated blur-radius clamp consistently.
    fn text_shadow_item(self, specified: TextShadowItem) -> TextShadowItem {
        let computed =
            resolve_text_shadow_item(specified, self.font_size, self.own_line_height, self.ctx);
        TextShadowItem {
            offset_x: TextShadowLength::Length(Length::Px(computed.offset_x.px())),
            offset_y: TextShadowLength::Length(Length::Px(computed.offset_y.px())),
            blur_radius: TextShadowLength::Length(Length::Px(computed.blur_radius.px())),
            color: computed.color,
        }
    }

    /// Convert the four `border-radius` corners from computed lengths back
    /// to the `Length::Px` representation carried by `PropertyValue`, with a
    /// mixed `calc()` kept as one.
    /// The page bag has the same computed-value contract as the element path's
    /// `ComputedValues`, but reuses specified-side payload types to preserve
    /// the existing bag API.
    fn corner_radius_value(
        self,
        specified: crate::property::CornerRadius<LengthPercentageOrCalc>,
    ) -> crate::property::CornerRadius<LengthPercentageOrCalc> {
        specified.map(|axis| self.lpc(axis))
    }

    fn border_radius_value(self, specified: &BorderRadius) -> BorderRadius {
        let computed =
            resolve_border_radius(*specified, self.font_size, self.own_line_height, self.ctx);
        BorderRadius {
            top_left: computed.top_left.map(lift_length_percentage_or_calc),
            top_right: computed.top_right.map(lift_length_percentage_or_calc),
            bottom_right: computed.bottom_right.map(lift_length_percentage_or_calc),
            bottom_left: computed.bottom_left.map(lift_length_percentage_or_calc),
        }
    }

    /// Convert one `box-shadow` item from computed lengths back to the
    /// page bag's `BoxShadowItem`. Keep `color` unchanged because it has no
    /// length in the resolution layer.
    fn box_shadow_item(self, specified: BoxShadowItem) -> BoxShadowItem {
        let computed =
            resolve_box_shadow_item(specified, self.font_size, self.own_line_height, self.ctx);
        BoxShadowItem {
            offset_x: Length::Px(computed.offset_x.px()),
            offset_y: Length::Px(computed.offset_y.px()),
            blur_radius: Length::Px(computed.blur_radius.px()),
            spread_radius: Length::Px(computed.spread_radius.px()),
            color: computed.color,
            inset: computed.inset,
        }
    }

    /// Convert the computed value with an absolutized `outline` width back
    /// to a `PropertyValue` payload. An outline does not affect box model
    /// dimensions, so the page phase only resolves its value.
    fn outline_value(self, specified: Outline) -> Outline {
        let computed = resolve_outline(specified, self.font_size, self.own_line_height, self.ctx);
        Outline {
            width: Length::Px(computed.width().px()),
            style: computed.style(),
            color: computed.color,
        }
    }

    /// Absolutize the `<length-percentage>` slots of `transform` and convert
    /// back to the page bag's `TransformFunction`. As with `lp`, lengths
    /// become `Px` while percentages remain `Percent`. Keep the six `<number>`
    /// slots of `matrix` and the `<angle>` slots of `rotate`/`skew` unchanged.
    fn transform_function(self, specified: TransformFunction) -> TransformFunction {
        match specified {
            TransformFunction::Matrix(m) => TransformFunction::Matrix(m),
            TransformFunction::Translate(tx, ty) => {
                TransformFunction::Translate(self.signed_lpc(tx), self.signed_lpc(ty))
            }
            TransformFunction::TranslateX(v) => TransformFunction::TranslateX(self.signed_lpc(v)),
            TransformFunction::TranslateY(v) => TransformFunction::TranslateY(self.signed_lpc(v)),
            TransformFunction::Scale(x, y) => TransformFunction::Scale(x, y),
            TransformFunction::ScaleX(v) => TransformFunction::ScaleX(v),
            TransformFunction::ScaleY(v) => TransformFunction::ScaleY(v),
            TransformFunction::Rotate(a) => TransformFunction::Rotate(a),
            TransformFunction::Skew(ax, ay) => TransformFunction::Skew(ax, ay),
            TransformFunction::SkewX(a) => TransformFunction::SkewX(a),
            TransformFunction::SkewY(a) => TransformFunction::SkewY(a),
        }
    }
}

/// A computed `<length-percentage> | auto` or sizing keyword as the specified
/// value it round-trips to.
fn lift_length_percentage_or_auto(computed: ComputedLengthPercentageOrAuto) -> LengthOrAuto {
    match computed {
        ComputedLengthPercentageOrAuto::Auto => LengthOrAuto::Auto,
        ComputedLengthPercentageOrAuto::Px(v) => LengthOrAuto::Length(Length::Px(v)),
        ComputedLengthPercentageOrAuto::Percent(p) => LengthOrAuto::Length(Length::Percent(p)),
        ComputedLengthPercentageOrAuto::Calc(value) => LengthOrAuto::Calc(value),
        ComputedLengthPercentageOrAuto::Math(value) => {
            LengthOrAuto::Math(crate::property::LengthMath::from_computed(&value))
        }
        ComputedLengthPercentageOrAuto::MinContent => LengthOrAuto::MinContent,
        ComputedLengthPercentageOrAuto::MaxContent => LengthOrAuto::MaxContent,
        ComputedLengthPercentageOrAuto::FitContent => LengthOrAuto::FitContent,
        ComputedLengthPercentageOrAuto::Stretch => LengthOrAuto::Stretch,
        ComputedLengthPercentageOrAuto::FitContentOf(limit) => {
            LengthOrAuto::FitContentOf(lift_length_percentage_or_calc(limit))
        }
    }
}

/// The style values that gate page-context widths in phase 3.
#[derive(Clone, Copy)]
pub(super) struct PageStyleGates {
    border_styles: Sides<BorderStyle>,
    column_rule_style: BorderStyle,
    outline_style: OutlineStyle,
}

impl PageStyleGates {
    /// Construct the computed style values used by page-context phase 3.
    pub(super) fn new(
        border_styles: Sides<BorderStyle>,
        column_rule_style: BorderStyle,
        outline_style: OutlineStyle,
    ) -> Self {
        Self {
            border_styles,
            column_rule_style,
            outline_style,
        }
    }
}

/// **phase 3** for the page context — absolutize one winner against the page
/// context's own `font-size` and apply the border and column-rule style gates.
///
/// Page-path sibling of the element path's
/// [`crate::specified::SpecifiedValues::finalize`] (`absolutize_with`); both
/// call the same [`crate::resolve`] functions. Keyword-only and already
/// computed-equivalent values pass through unchanged; length-bearing values
/// have relative units resolved to `px`, while `<percentage>` stays symbolic
/// for the used-value layer (see
/// [`PageCascadeResult::declarations`](super::PageCascadeResult::declarations)).
///
/// The match has no wildcard arm, like
/// [`crate::cascade::apply_value`] / [`crate::cascade::resolve_against_inherited`]:
/// a new length-bearing [`PropertyValue`] variant must be classified here
/// explicitly rather than leak into `declarations` as a specified value.
///
/// # Parameters
///
/// - `value`: phase-2 output ([`crate::cascade::ResolvedAgainstInherited`]).
/// - `font_size`: this page context's own resolved `font-size` (`em` basis).
/// - `own_line_height`: this context's own `lh` basis, from
///   [`page_context_line_height_basis`](super::cascade::page_context_line_height_basis);
///   `rlh` uses `ctx.root_line_height` instead.
/// - `style_gates`: the context's style winners, which gate `border-*-width`,
///   `column-rule-width`, and `outline-width`.
/// - `overflow_pair`: the raw `overflow-x`/`overflow-y` winners from
///   [`page_context_overflow_pair`](super::cascade::page_context_overflow_pair),
///   since [`resolve_overflow`]'s cross-axis coupling needs both axes while
///   this function sees one winner at a time.
pub(super) fn absolutize_in_page_context(
    value: ResolvedAgainstInherited,
    font_size: ComputedLength,
    own_line_height: Option<ComputedLength>,
    ctx: &ResolveContext,
    style_gates: PageStyleGates,
    overflow_pair: OverflowXY,
) -> PropertyValue {
    let PageStyleGates {
        border_styles,
        column_rule_style,
        outline_style,
    } = style_gates;
    let border_width_is_computed: [bool; 5] =
        std::array::from_fn(|index| value.border_width_is_computed(index));
    let value = value.into_property_value();
    let basis = PageLengthBasis {
        font_size,
        own_line_height,
        ctx,
    };

    match value {
        // ── already computed-equivalent after phase 2 ──────────────────────
        // `font-size` is already phase-2 output (`Length::Px`); re-absolutizing it
        // here would apply it against its own value instead of the parent's.
        v @ (PropertyValue::All(_)
        | PropertyValue::Color(_)
        | PropertyValue::ModernColor(_)
        | PropertyValue::CustomProperty(_)
        | PropertyValue::Deferred(_)
        | PropertyValue::GridArea(_)
        | PropertyValue::ContextualColor(_)
        | PropertyValue::ContextualShorthand(_)
        | PropertyValue::BackgroundColor(_)
        | PropertyValue::FontFamily(_)
        | PropertyValue::FontSize(_)
        | PropertyValue::FontWeight(_)
        | PropertyValue::Display(_)
        | PropertyValue::ListStyleType(_)
        | PropertyValue::ListStyle(_)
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
        | PropertyValue::Direction(_)
        | PropertyValue::BorderTopStyle(_)
        | PropertyValue::BorderRightStyle(_)
        | PropertyValue::BorderBottomStyle(_)
        | PropertyValue::BorderLeftStyle(_)
        | PropertyValue::BorderTopColor(_)
        | PropertyValue::BorderRightColor(_)
        | PropertyValue::BorderBottomColor(_)
        | PropertyValue::BorderLeftColor(_)
        | PropertyValue::BorderTopWidthCssWide(_)
        | PropertyValue::BorderRightWidthCssWide(_)
        | PropertyValue::BorderBottomWidthCssWide(_)
        | PropertyValue::BorderLeftWidthCssWide(_)
        | PropertyValue::BorderTopStyleCssWide(_)
        | PropertyValue::BorderRightStyleCssWide(_)
        | PropertyValue::BorderBottomStyleCssWide(_)
        | PropertyValue::BorderLeftStyleCssWide(_)
        | PropertyValue::BorderTopColorCssWide(_)
        | PropertyValue::BorderRightColorCssWide(_)
        | PropertyValue::BorderBottomColorCssWide(_)
        | PropertyValue::BorderLeftColorCssWide(_)
        | PropertyValue::OutlineStyle(_)
        | PropertyValue::OutlineColor(_)
        | PropertyValue::BoxSizing(_)
        | PropertyValue::TextDecorationLine(_)
        | PropertyValue::TextDecorationStyle(_)
        | PropertyValue::TextDecorationColor(_)
        | PropertyValue::TextDecorationSkipInk(_)
        | PropertyValue::TextDecorationSkipSpaces(_)
        | PropertyValue::TextEmphasisPosition(_)
        | PropertyValue::TextEmphasisStyle(_)
        | PropertyValue::TextEmphasisColor(_)
        | PropertyValue::TextEmphasis(_)
        | PropertyValue::TextUnderlinePosition(_)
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
        | PropertyValue::FontVariantCaps(_)
        | PropertyValue::TextTransform(_)
        | PropertyValue::Visibility(_)
        | PropertyValue::ZIndex(_)
        | PropertyValue::WordBreak(_)
        | PropertyValue::OverflowWrap(_)
        | PropertyValue::BreakBefore(_)
        | PropertyValue::BreakAfter(_)
        | PropertyValue::BreakInside(_)
        | PropertyValue::Float(_)
        | PropertyValue::Clear(_)
        | PropertyValue::WhiteSpace(_)
        | PropertyValue::WhiteSpaceCollapse(_)
        | PropertyValue::TextWrap(_)
        | PropertyValue::TextWrapStyle(_)
        | PropertyValue::TextWrapShorthand(_)
        | PropertyValue::TextSpacingShorthand(_)
        | PropertyValue::Hyphens(_)
        | PropertyValue::HyphenateCharacter(_)
        | PropertyValue::HyphenateLimitChars(_)
        | PropertyValue::LineBreak(_)
        | PropertyValue::TextJustify(_)
        | PropertyValue::TextAlignAll(_)
        | PropertyValue::TextAlignLast(_)
        | PropertyValue::TextCombineUpright(_)
        | PropertyValue::TextOrientation(_)
        | PropertyValue::UnicodeBidi(_)
        | PropertyValue::Page(_)
        | PropertyValue::ColumnFill(_)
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
        | PropertyValue::ColumnRuleStyle(_)
        | PropertyValue::ColumnRuleColor(_)
        | PropertyValue::RowRuleStyle(_)
        | PropertyValue::RowRuleColor(_)
        | PropertyValue::ColumnRuleBreak(_)
        | PropertyValue::RowRuleBreak(_)
        | PropertyValue::ColumnRuleVisibilityItems(_)
        | PropertyValue::RowRuleVisibilityItems(_)
        | PropertyValue::RuleOverlap(_)
        | PropertyValue::GapRuleShorthand(_)
        | PropertyValue::GapRuleList(
            crate::property::GapRuleList::Style { .. } | crate::property::GapRuleList::Color { .. },
        )
        | PropertyValue::ColumnCount(_)
        | PropertyValue::ColumnWidth(ColumnWidthValue::Auto)
        | PropertyValue::ColumnHeight(ColumnWidthValue::Auto)
        | PropertyValue::ColumnWrap(_)
        | PropertyValue::FlexDirection(_)
        | PropertyValue::FlexWrap(_)
        | PropertyValue::FlexGrow(_)
        | PropertyValue::FlexShrink(_)
        | PropertyValue::FlexFlow(_)
        | PropertyValue::Order(_)
        | PropertyValue::JustifyContent(_)
        | PropertyValue::AlignContent(_)
        | PropertyValue::AlignItems(_)
        | PropertyValue::AlignSelf(_)
        | PropertyValue::PlaceContent(_)
        | PropertyValue::Quotes(_)
        | PropertyValue::QuotesAuto
        | PropertyValue::GridTemplateAreas(_)
        | PropertyValue::GridAutoFlow(_)
        | PropertyValue::GridRowStart(_)
        | PropertyValue::GridRowEnd(_)
        | PropertyValue::GridColumnStart(_)
        | PropertyValue::GridColumnEnd(_)
        | PropertyValue::GridRow(_)
        | PropertyValue::GridColumn(_)
        | PropertyValue::JustifyItems(_)
        | PropertyValue::JustifySelf(_)
        | PropertyValue::PlaceItems(_)
        | PropertyValue::PlaceSelf(_)
        | PropertyValue::Orphans(_)
        | PropertyValue::Widows(_)
        | PropertyValue::BackgroundRepeat(_)
        | PropertyValue::BackgroundAttachment(_)
        | PropertyValue::BackgroundClip(_)
        | PropertyValue::BackgroundBlendMode(_)
        | PropertyValue::BackgroundOrigin(_)
        | PropertyValue::MaskRepeat(_)
        | PropertyValue::MaskOrigin(_)
        | PropertyValue::MaskClip(_)
        | PropertyValue::MaskComposite(_)
        | PropertyValue::MaskMode(_)

        | PropertyValue::ObjectFit(_)
        | PropertyValue::ImageRendering(_)
        | PropertyValue::Isolation(_)
        | PropertyValue::TransformBox(_)
        | PropertyValue::ShapeOutside(_)
        | PropertyValue::ShapeImageThreshold(_)
        | PropertyValue::CornerShape(_)
        | PropertyValue::CornerTopLeftShape(_)
        | PropertyValue::CornerTopRightShape(_)
        | PropertyValue::CornerBottomRightShape(_)
        | PropertyValue::CornerBottomLeftShape(_)
        | PropertyValue::TextBoxTrim(_)
        | PropertyValue::TextBoxEdge(_)
        | PropertyValue::TextBox(_)
        | PropertyValue::BoxDecorationBreak(_)
        | PropertyValue::MixBlendMode(_)
        | PropertyValue::Contain(_)
        | PropertyValue::ContainerType(_)
        | PropertyValue::ContainIntrinsicWidth(_)
        | PropertyValue::ContainIntrinsicHeight(_)
        | PropertyValue::ContainIntrinsicSize(_)
        | PropertyValue::WillChange(_)

        | PropertyValue::ClipPath(_)
        | PropertyValue::BorderShape(_)
        | PropertyValue::InitialLetter(_)
        // `filter`'s computed value is as specified: embedded lengths stay untouched.
        | PropertyValue::Filter(_)
        | PropertyValue::BackdropFilter(_)
        | PropertyValue::TableLayout(_)
        | PropertyValue::TextOverflow(_)
        | PropertyValue::LineClamp(_)
        | PropertyValue::WebkitBoxOrient(_)
        | PropertyValue::BorderCollapse(_)
        | PropertyValue::CaptionSide(_)
        | PropertyValue::EmptyCells(_)) => v,
        // Preserve specified order until the page context produces its computed value.
        PropertyValue::FontVariationSettings(settings) => {
            PropertyValue::FontVariationSettings(settings.canonicalized())
        }
        PropertyValue::FontFeatureSettings(settings) => {
            PropertyValue::FontFeatureSettings(settings.canonicalized())
        }
        PropertyValue::ColumnRule(rule) => {
            PropertyValue::ColumnRule(basis.border(rule, border_width_is_computed[4]))
        }
        PropertyValue::ColumnRuleWidth(width) => {
            let border = Border {
                width,
                style: column_rule_style,
                color: BorderColor::CurrentColor,
            };
            PropertyValue::ColumnRuleWidth(Length::Px(
                resolve_border_with_width_provenance(
                    border,
                    font_size,
                    own_line_height,
                    border_width_is_computed[4],
                    ctx,
                )
                .width
                .px(),
            ))
        }
        PropertyValue::RowRuleWidth(width) => PropertyValue::RowRuleWidth(Length::Px(
            resolve_length(width, font_size, own_line_height, ctx).px(),
        )),
        PropertyValue::GapRuleList(crate::property::GapRuleList::Width {
            row,
            list,
            computed,
        }) => {
            PropertyValue::GapRuleList(crate::property::GapRuleList::Width {
                row,
                computed,
                list: list
                    .iter()
                    .map(|item| crate::property::GapRuleListItem {
                        repeat: item.repeat,
                        values: item
                            .values
                            .iter()
                            .map(|&width| {
                                Length::Px(
                                    resolve_length(width, font_size, own_line_height, ctx).px(),
                                )
                            })
                            .collect(),
                    })
                    .collect(),
            })
        }
        PropertyValue::GapRuleInset(slot, inset) => {
            PropertyValue::GapRuleInset(slot, basis.lpn(inset))
        }
        PropertyValue::ColumnWidth(ColumnWidthValue::Length(length)) => {
            PropertyValue::ColumnWidth(ColumnWidthValue::Length(Length::Px(
                resolve_length(length, font_size, own_line_height, ctx).px(),
            )))
        }
        PropertyValue::ColumnHeight(ColumnWidthValue::Length(length)) => {
            PropertyValue::ColumnHeight(ColumnWidthValue::Length(Length::Px(
                resolve_length(length, font_size, own_line_height, ctx).px(),
            )))
        }
        // cov:ignore: page-context shorthand absolutization is defensive and not part of the focused layout path.
        PropertyValue::Columns(shorthand) => {
            let absolute = |value: ColumnWidthValue| match value {
                ColumnWidthValue::Auto => ColumnWidthValue::Auto,
                ColumnWidthValue::Length(length) => ColumnWidthValue::Length(Length::Px(
                    resolve_length(length, font_size, own_line_height, ctx).px(),
                )),
            };
            PropertyValue::Columns(ColumnsShorthand {
                width: absolute(shorthand.width),
                count: shorthand.count,
                height: absolute(shorthand.height),
            })
        }
        // ── background-image / mask-image ───────────────────────────────
        PropertyValue::BackgroundImage(img) => PropertyValue::BackgroundImage(
            img.iter()
                .map(|image| {
                    crate::resolve::resolve_background_image(
                        image.clone(),
                        font_size,
                        own_line_height,
                        ctx,
                    )
                })
                .collect(),
        ),
        PropertyValue::MaskImage(images) => PropertyValue::MaskImage(
            images
                .iter()
                .map(|img| {
                    crate::resolve::resolve_background_image(
                        img.clone(),
                        font_size,
                        own_line_height,
                        ctx,
                    )
                })
                .collect(),
        ),
        // ── border-image ─────────────────────────────────────────────────
        PropertyValue::BorderImageSource(img) => PropertyValue::BorderImageSource(
            crate::resolve::resolve_background_image(img, font_size, own_line_height, ctx),
        ),
        PropertyValue::BorderImageWidth(sides) => {
            PropertyValue::BorderImageWidth(Box::new(sides.map(|side| match side {
                BorderImageWidthSide::LengthPercentage(length) => {
                    BorderImageWidthSide::LengthPercentage(basis.lpc(length))
                }
                other => other,
            })))
        }
        PropertyValue::BorderImageOutset(sides) => {
            PropertyValue::BorderImageOutset(sides.map(|side| match side {
                BorderImageOutsetSide::Length(length) => BorderImageOutsetSide::Length(Length::Px(
                    resolve_length(length, font_size, own_line_height, ctx).px(),
                )),
                other => other,
            }))
        }
        v @ (PropertyValue::BorderImageSlice(_)
        | PropertyValue::BorderImageRepeat(_)
        | PropertyValue::BorderImage(_)) => v,
        // ── font-size: larger / smaller ──────────────────────────────────
        // Unreachable through `cascade_page` (phase 2 resolves it); kept panic-free
        // for direct callers, converging to the same `FontSize(Px(_))` shape.
        PropertyValue::FontSizeRelative(rel) => {
            PropertyValue::FontSize(Length::Px(resolve_relative_font_size(rel, font_size.px())))
        }
        // ── font-size: <absolute-size> ───────────────────────────────────
        // Also resolved in phase 2 for `cascade_page`; the page context uses
        // the default `medium` (see `resolve_against_inherited`).
        PropertyValue::FontSizeKeyword(keyword) => PropertyValue::FontSize(Length::Px(
            keyword.px_for_medium(crate::computed::INITIAL_FONT_SIZE_PX),
        )),
        // ── font-size: calc() ─────────────────────────────────────────────
        // Also resolved in phase 2 for `cascade_page`.
        PropertyValue::FontSizeCalc(calc) => PropertyValue::FontSize(Length::Px(
            crate::resolve::resolve_font_size_calc(calc, font_size, ctx.root_line_height, ctx)
                .px(),
        )),
        // ── line-height ───────────────────────────────────────────────────
        // `lh`/`rlh` self-references resolve against the root, hence
        // `ctx.root_line_height` rather than `own_line_height`.
        PropertyValue::LineHeight(lh) => PropertyValue::LineHeight(lift_line_height(
            resolve_line_height(lh, font_size, ctx.root_line_height, ctx),
        )),
        // ── text-indent ───────────────────────────────────────────────────
        PropertyValue::TextIndent(v) => {
            let length = match v.length {
                TextIndentLength::Length(length) => TextIndentLength::Length(basis.lp(length)),
                TextIndentLength::Calc(calc) => {
                    lift_text_indent(resolve_text_indent_calc(calc, font_size))
                }
            };
            PropertyValue::TextIndent(TextIndentValue {
                length,
                hanging: v.hanging,
                each_line: v.each_line,
            })
        }
        // ── padding ───────────────────────────────────────────────────────
        PropertyValue::PaddingTop(v) => PropertyValue::PaddingTop(basis.padding(v)),
        PropertyValue::PaddingRight(v) => PropertyValue::PaddingRight(basis.padding(v)),
        PropertyValue::PaddingBottom(v) => PropertyValue::PaddingBottom(basis.padding(v)),
        PropertyValue::PaddingLeft(v) => PropertyValue::PaddingLeft(basis.padding(v)),
        // Shorthand fall-throughs: unreachable through `cascade_page` (shorthands are
        // expanded first) but kept as real arms, not `unreachable!`, so the cascade
        // stays panic-free for direct callers.
        PropertyValue::Padding(sides) => {
            PropertyValue::Padding(Box::new(sides.map(|l| basis.padding(l))))
        }
        PropertyValue::PaddingInline(pair) => {
            PropertyValue::PaddingInline(pair.map(|l| basis.padding(l)))
        }
        PropertyValue::PaddingBlock(pair) => {
            PropertyValue::PaddingBlock(pair.map(|l| basis.padding(l)))
        }
        // ── margin ────────────────────────────────────────────────────────
        PropertyValue::MarginTop(v) => PropertyValue::MarginTop(basis.margin_lpa(v)),
        PropertyValue::MarginRight(v) => PropertyValue::MarginRight(basis.margin_lpa(v)),
        PropertyValue::MarginBottom(v) => PropertyValue::MarginBottom(basis.margin_lpa(v)),
        PropertyValue::MarginLeft(v) => PropertyValue::MarginLeft(basis.margin_lpa(v)),
        // Inherit markers are normally resolved in phase 2. Keep them
        // panic-free if an internal caller bypasses that phase.
        v @ (PropertyValue::MarginTopInherit
        | PropertyValue::MarginRightInherit
        | PropertyValue::MarginBottomInherit
        | PropertyValue::MarginLeftInherit
        | PropertyValue::MarginInherit) => v,
        PropertyValue::Margin(sides) => {
            PropertyValue::Margin(Box::new(sides.map(|l| basis.margin_lpa(l))))
        }
        PropertyValue::MarginInline(pair) => {
            PropertyValue::MarginInline(pair.map(|l| basis.margin_lpa(l)))
        }
        PropertyValue::MarginBlock(pair) => {
            PropertyValue::MarginBlock(pair.map(|l| basis.margin_lpa(l)))
        }
        // ── border-*-width (absolutized **and** style-gated) ──────────────
        // A `none`/`hidden` style computes the width to 0, hence `border_styles`.
        PropertyValue::BorderTopWidth(w) => {
            PropertyValue::BorderTopWidth(basis.border_width(
                w,
                border_styles.top,
                border_width_is_computed[0],
            ))
        }
        PropertyValue::BorderRightWidth(w) => {
            PropertyValue::BorderRightWidth(basis.border_width(
                w,
                border_styles.right,
                border_width_is_computed[1],
            ))
        }
        PropertyValue::BorderBottomWidth(w) => {
            PropertyValue::BorderBottomWidth(basis.border_width(
                w,
                border_styles.bottom,
                border_width_is_computed[2],
            ))
        }
        PropertyValue::BorderLeftWidth(w) => {
            PropertyValue::BorderLeftWidth(basis.border_width(
                w,
                border_styles.left,
                border_width_is_computed[3],
            ))
        }
        // Each side gates on the style it carries itself, not on `border_styles`.
        PropertyValue::Border(sides) => PropertyValue::Border(Sides {
            top: basis.border(sides.top, border_width_is_computed[0]),
            right: basis.border(sides.right, border_width_is_computed[1]),
            bottom: basis.border(sides.bottom, border_width_is_computed[2]),
            left: basis.border(sides.left, border_width_is_computed[3]),
        }),
        PropertyValue::BorderTop(border) => {
            PropertyValue::BorderTop(basis.border(border, border_width_is_computed[0]))
        }
        // The flow-relative axis shorthands are expanded before the page
        // cascade. A value that reaches here only has its widths absolutized:
        // the width forms carry no style, so the style each edge ends up with
        // is settled by the longhands the value expands into.
        PropertyValue::BorderBlock(ref sides)
        | PropertyValue::BorderInline(ref sides)
        | PropertyValue::BorderBlockWidth(ref sides)
        | PropertyValue::BorderBlockStyle(ref sides)
        | PropertyValue::BorderBlockColor(ref sides)
        | PropertyValue::BorderInlineWidth(ref sides)
        | PropertyValue::BorderInlineStyle(ref sides)
        | PropertyValue::BorderInlineColor(ref sides) => {
            let edge = |border: Border| Border {
                width: basis.border_width(border.width, BorderStyle::Solid, false),
                ..border
            };
            let sides = crate::property::StartEnd {
                start: edge(sides.start),
                end: edge(sides.end),
            };
            PropertyValue::border_axis(value.key(), sides).unwrap_or(value)
        }
        PropertyValue::BorderRight(border) => {
            PropertyValue::BorderRight(basis.border(border, border_width_is_computed[1]))
        }
        PropertyValue::BorderBottom(border) => {
            PropertyValue::BorderBottom(basis.border(border, border_width_is_computed[2]))
        }
        PropertyValue::BorderLeft(border) => {
            PropertyValue::BorderLeft(basis.border(border, border_width_is_computed[3]))
        }
        v @ (
            PropertyValue::BorderCssWide(_)
            | PropertyValue::BorderTopCssWide(_)
            | PropertyValue::BorderRightCssWide(_)
            | PropertyValue::BorderBottomCssWide(_)
            | PropertyValue::BorderLeftCssWide(_)
        ) => v,
        PropertyValue::BorderStyle(sides) => PropertyValue::BorderStyle(sides),
        PropertyValue::BorderWidth(sides) => {
            PropertyValue::BorderWidth(Sides {
                top: basis.border_width(
                    sides.top,
                    border_styles.top,
                    border_width_is_computed[0],
                ),
                right: basis.border_width(
                    sides.right,
                    border_styles.right,
                    border_width_is_computed[1],
                ),
                bottom: basis.border_width(
                    sides.bottom,
                    border_styles.bottom,
                    border_width_is_computed[2],
                ),
                left: basis.border_width(
                    sides.left,
                    border_styles.left,
                    border_width_is_computed[3],
                ),
            })
        }
        PropertyValue::BorderColor(sides) => PropertyValue::BorderColor(sides),
        // ── border-radius / box-shadow / outline ─────────────────────────
        PropertyValue::BorderRadius(v) => PropertyValue::BorderRadius(Box::new(basis.border_radius_value(&v))),
        PropertyValue::BorderRadiusInherit => PropertyValue::BorderRadiusInherit,
        PropertyValue::BorderRadiusTopLeft(v) => PropertyValue::BorderRadiusTopLeft(basis.corner_radius_value(v)),
        PropertyValue::BorderRadiusTopRight(v) => PropertyValue::BorderRadiusTopRight(basis.corner_radius_value(v)),
        PropertyValue::BorderRadiusBottomRight(v) => PropertyValue::BorderRadiusBottomRight(basis.corner_radius_value(v)),
        PropertyValue::BorderRadiusBottomLeft(v) => PropertyValue::BorderRadiusBottomLeft(basis.corner_radius_value(v)),
        PropertyValue::BoxShadow(items) => PropertyValue::BoxShadow(if items.is_empty() {
            items
        } else {
            Arc::new(
                items
                    .iter()
                    .map(|item| basis.box_shadow_item(*item))
                    .collect(),
            )
        }),
        PropertyValue::Outline(v) => PropertyValue::Outline(basis.outline_value(v)),
        PropertyValue::OutlineWidth(v) => {
            PropertyValue::OutlineWidth(basis.outline_width(v, outline_style))
        }
        PropertyValue::OutlineOffset(v) => {
            PropertyValue::OutlineOffset(Length::Px(
                resolve_length(v, font_size, own_line_height, ctx).px(),
            ))
        }
        // A percentage of `shape-margin` stays one: it resolves against the
        // containing block in layout (CSS Shapes 1 §6.3).
        PropertyValue::ShapeMargin(v) => PropertyValue::ShapeMargin(match v {
            Length::Percent(_) => v,
            v => Length::Px(resolve_length(v, font_size, own_line_height, ctx).px()),
        }),
        PropertyValue::OverflowClipMargin(v) => PropertyValue::OverflowClipMargin(crate::property::OverflowClipMargin {
            visual_box: v.visual_box,
            offset: Length::Px(resolve_length(v.offset, font_size, own_line_height, ctx).px()),
        }),
        // ── width / height / max-* / min-* ──────────────────────────────
        PropertyValue::Width(v) => PropertyValue::Width(basis.size_lpa(v)),
        PropertyValue::Height(v) => PropertyValue::Height(basis.size_lpa(v)),
        PropertyValue::MaxWidth(v) => PropertyValue::MaxWidth(basis.size_lpa(v)),
        PropertyValue::MaxHeight(v) => PropertyValue::MaxHeight(basis.size_lpa(v)),
        PropertyValue::MinWidth(v) => PropertyValue::MinWidth(basis.size_lpa(v)),
        PropertyValue::MinHeight(v) => PropertyValue::MinHeight(basis.size_lpa(v)),
        PropertyValue::MinBlockSize(v) => PropertyValue::MinBlockSize(basis.size_lpa(v)),
        PropertyValue::MinInlineSize(v) => PropertyValue::MinInlineSize(basis.size_lpa(v)),
        PropertyValue::MaxInlineSize(v) => PropertyValue::MaxInlineSize(basis.size_lpa(v)),
        PropertyValue::MaxBlockSize(v) => PropertyValue::MaxBlockSize(basis.size_lpa(v)),
        PropertyValue::InlineSize(v) => PropertyValue::InlineSize(basis.size_lpa(v)),
        PropertyValue::BlockSize(v) => PropertyValue::BlockSize(basis.size_lpa(v)),
        PropertyValue::Top(v) => PropertyValue::Top(basis.lpa(v)),
        PropertyValue::Right(v) => PropertyValue::Right(basis.lpa(v)),
        PropertyValue::Bottom(v) => PropertyValue::Bottom(basis.lpa(v)),
        PropertyValue::Left(v) => PropertyValue::Left(basis.lpa(v)),
        // Shorthand fall-throughs, as for `Margin` above.
        PropertyValue::Inset(sides) => PropertyValue::Inset(Box::new(sides.map(|l| basis.lpa(l)))),
        PropertyValue::InsetInline(pair) => PropertyValue::InsetInline(pair.map(|l| basis.lpa(l))),
        PropertyValue::InsetBlock(pair) => PropertyValue::InsetBlock(pair.map(|l| basis.lpa(l))),
        // ── background-size / background-position ───────────────────────
        PropertyValue::BackgroundSize(v) => PropertyValue::BackgroundSize(
            v.iter().map(|size| basis.background_size(size.clone())).collect(),
        ),
        PropertyValue::BackgroundPosition(v) => {
            PropertyValue::BackgroundPosition(v.iter().map(|p| basis.css_position(*p)).collect())
        }
        PropertyValue::MaskSize(v) => PropertyValue::MaskSize(
            v.iter().map(|size| basis.background_size(size.clone())).collect(),
        ),
        PropertyValue::MaskPosition(v) => {
            PropertyValue::MaskPosition(v.iter().map(|p| basis.css_position(*p)).collect())
        }
        PropertyValue::BackgroundPositionX(v) => PropertyValue::BackgroundPositionX(
            v.iter().map(|p| basis.css_position_offset(*p)).collect(),
        ),
        PropertyValue::BackgroundPositionY(v) => PropertyValue::BackgroundPositionY(
            v.iter().map(|p| basis.css_position_offset(*p)).collect(),
        ),
        PropertyValue::Background(mut shorthand) => {
            for layer in shorthand.layers.iter_mut() {
                layer.image = crate::resolve::resolve_background_image(
                    std::mem::replace(&mut layer.image, crate::property::BackgroundImage::None),
                    font_size,
                    own_line_height,
                    ctx,
                );
                layer.position = basis.css_position(layer.position);
                layer.size = basis.background_size(layer.size.clone());
            }
            PropertyValue::Background(shorthand)
        }
        PropertyValue::Mask(mut shorthand) => {
            for layer in shorthand.layers.iter_mut() {
                layer.image = crate::resolve::resolve_background_image(
                    std::mem::replace(&mut layer.image, crate::property::BackgroundImage::None),
                    font_size,
                    own_line_height,
                    ctx,
                );
                layer.position = basis.css_position(layer.position);
                layer.size = basis.background_size(layer.size.clone());
            }
            PropertyValue::Mask(shorthand)
        }
        // ── text-decoration-thickness / text-decoration-inset ────────────
        PropertyValue::TextDecorationThickness(t) => {
            PropertyValue::TextDecorationThickness(match t {
                TextDecorationThickness::Auto | TextDecorationThickness::FromFont => t,
                TextDecorationThickness::Length(l) => {
                    TextDecorationThickness::Length(Length::Px(
                        resolve_length(l, font_size, own_line_height, ctx).px(),
                    ))
                }
            })
        }
        PropertyValue::TextDecorationInset(inset) => {
            PropertyValue::TextDecorationInset(match inset {
                TextDecorationInset::Auto => TextDecorationInset::Auto,
                TextDecorationInset::Lengths { start, end } => {
                    TextDecorationInset::Lengths {
                        start: Length::Px(resolve_length(start, font_size, own_line_height, ctx).px()),
                        end: Length::Px(resolve_length(end, font_size, own_line_height, ctx).px()),
                    }
                }
            })
        }
        PropertyValue::TextUnderlineOffset(value) => {
            PropertyValue::TextUnderlineOffset(match value {
                TextUnderlineOffset::Auto => TextUnderlineOffset::Auto,
                // Percentages inherit as relative values.
                TextUnderlineOffset::Length(Length::Percent(percent)) => {
                    TextUnderlineOffset::Length(Length::Percent(percent))
                }
                TextUnderlineOffset::Length(length) => TextUnderlineOffset::Length(Length::Px(
                    resolve_length(length, font_size, own_line_height, ctx).px(),
                )),
                TextUnderlineOffset::Calc(calc) => match resolve_text_indent_calc(calc, font_size) {
                    ComputedTextIndent::Px(px) => {
                        TextUnderlineOffset::Length(Length::Px(px))
                    }
                    ComputedTextIndent::Percent(percent) => {
                        TextUnderlineOffset::Length(Length::Percent(percent))
                    }
                    ComputedTextIndent::Calc(calc) => {
                        TextUnderlineOffset::Calc(LengthPercentageCalc {
                            percent: calc.percent,
                            px: calc.px,
                            em: 0.0,
                            ch: 0.0,
                        })
                    }
                },
            })
        }
        PropertyValue::TextDecoration(shorthand) => {
            PropertyValue::TextDecoration(TextDecorationShorthand {
                thickness: match shorthand.thickness {
                    TextDecorationThickness::Auto | TextDecorationThickness::FromFont => {
                        shorthand.thickness
                    }
                    TextDecorationThickness::Length(l) => {
                        TextDecorationThickness::Length(Length::Px(
                            resolve_length(l, font_size, own_line_height, ctx).px(),
                        ))
                    }
                },
                ..shorthand
            })
        }
        PropertyValue::Font(shorthand) => PropertyValue::Font(Box::new(FontShorthand {
            size: match shorthand.size {
                FontShorthandSize::Absolute(length) => FontShorthandSize::Absolute(Length::Px(
                    resolve_length(length, font_size, own_line_height, ctx).px(),
                )),
                FontShorthandSize::Relative(relative) => FontShorthandSize::Absolute(Length::Px(
                    resolve_relative_font_size(relative, font_size.px()),
                )),
                FontShorthandSize::Keyword(keyword) => FontShorthandSize::Absolute(Length::Px(
                    keyword.px_for_medium(crate::computed::INITIAL_FONT_SIZE_PX),
                )),
                FontShorthandSize::Calc(calc) => FontShorthandSize::Absolute(Length::Px(
                    crate::resolve::resolve_font_size_calc(
                        calc,
                        font_size,
                        ctx.root_line_height,
                        ctx,
                    )
                    .px(),
                )),
            },
            line_height: lift_line_height(resolve_line_height(
                shorthand.line_height,
                font_size,
                ctx.root_line_height,
                ctx,
            )),
            ..*shorthand
        })),
        // ── object-position ──────────────────────────────────────────────
        PropertyValue::ObjectPosition(v) => PropertyValue::ObjectPosition(basis.css_position(v)),
        PropertyValue::TransformOrigin(position, z) => PropertyValue::TransformOrigin(
            basis.css_position(position),
            Length::Px(resolve_length(z, font_size, own_line_height, ctx).px()),
        ),
        // ── opacity ───────────────────────────────────────────────────────
        PropertyValue::Opacity(o) => PropertyValue::Opacity(o.clamp(0.0, 1.0)),
        // ── overflow-x / overflow-y ──────────────────────────────────────────
        // Cross-axis coupling: each axis resolves against the other axis's winner.
        PropertyValue::OverflowX(v) => PropertyValue::OverflowX(
            resolve_overflow(OverflowXY {
                x: v,
                y: overflow_pair.y,
            })
            .x,
        ),
        PropertyValue::OverflowY(v) => PropertyValue::OverflowY(
            resolve_overflow(OverflowXY {
                x: overflow_pair.x,
                y: v,
            })
            .y,
        ),
        PropertyValue::Overflow(pair) => PropertyValue::Overflow(resolve_overflow(pair)),
        // ── writing-mode ─────────────────────────────────────────────────
        // Standalone margin text supports all writing modes. Keep the computed
        // keyword so the page context can pass it to its margin boxes.
        PropertyValue::WritingMode(v) => PropertyValue::WritingMode(v),
        PropertyValue::RubyPosition(v) => PropertyValue::RubyPosition(v),
        // ── letter-spacing / word-spacing ───────────────────────────────────
        PropertyValue::LetterSpacing(v) => {
            PropertyValue::LetterSpacing(lift_letter_spacing(resolve_letter_spacing(
                v,
                font_size,
                own_line_height,
                ctx,
            )))
        }
        PropertyValue::WordSpacing(v) => {
            PropertyValue::WordSpacing(lift_word_spacing(resolve_word_spacing(
                v,
                font_size,
                own_line_height,
                ctx,
            )))
        }
        // ── tab-size ─────────────────────────────────────────────────────
        PropertyValue::TabSize(v) => {
            PropertyValue::TabSize(lift_tab_size(resolve_tab_size(v, font_size, own_line_height, ctx)))
        }
        // ── border-spacing ─────────────────────────────────────────────────
        PropertyValue::BorderSpacing(v) => {
            PropertyValue::BorderSpacing(lift_border_spacing(resolve_border_spacing(
                v,
                font_size,
                own_line_height,
                ctx,
            )))
        }
        // ── text-shadow ─────────────────────────────────────────────────────
        PropertyValue::TextShadow(items) => PropertyValue::TextShadow(if items.is_empty() {
            items
        } else {
            Arc::new(
                items
                    .iter()
                    .map(|item| basis.text_shadow_item(*item))
                    .collect(),
            )
        }),
        // ── vertical-align ───────────────────────────────────────────────
        PropertyValue::VerticalAlign(v) => {
            PropertyValue::VerticalAlign(resolve_vertical_align(v, font_size, own_line_height, ctx))
        }
        // ── flex-basis ────────────────────────────────────────────────────
        PropertyValue::FlexBasis(v) => PropertyValue::FlexBasis(basis.fb(v)),
        PropertyValue::Flex(f) => PropertyValue::Flex(FlexShorthand {
            grow: f.grow,
            shrink: f.shrink,
            basis: basis.fb(f.basis),
        }),
        // ── row-gap / column-gap ─────────────────────────────────────────
        PropertyValue::RowGap(v) => PropertyValue::RowGap(basis.lpn(v)),
        PropertyValue::ColumnGap(v) => PropertyValue::ColumnGap(basis.lpn(v)),
        PropertyValue::Gap(g) => PropertyValue::Gap(GapShorthand {
            row: basis.lpn(g.row),
            column: basis.lpn(g.column),
        }),
        // ── grid-template-columns / grid-template-rows ──────────────────────
        PropertyValue::GridTemplateColumns(v) => PropertyValue::GridTemplateColumns(basis.gtt(v)),
        PropertyValue::GridTemplateRows(v) => PropertyValue::GridTemplateRows(basis.gtt(v)),
        PropertyValue::GridTemplate(t) => PropertyValue::GridTemplate(basis.grid(t)),
        PropertyValue::Grid(g) => PropertyValue::Grid(basis.grid(g)),
        // ── grid-auto-columns / grid-auto-rows ───────────────────────────────
        PropertyValue::GridAutoColumns(v) => PropertyValue::GridAutoColumns(basis.gatl(&v)),
        PropertyValue::GridAutoRows(v) => PropertyValue::GridAutoRows(basis.gatl(&v)),
        // ── transform ────────────────────────────────────────────────────
        PropertyValue::Transform(items) => {
            if items.is_empty() {
                PropertyValue::Transform(items)
            } else {
                PropertyValue::Transform(Arc::new(
                    items
                        .iter()
                        .map(|f| basis.transform_function(*f))
                        .collect(),
                ))
            }
        }
        // Only `translate` carries lengths; `rotate` and `scale` pass through.
        PropertyValue::Translate(f) => PropertyValue::Translate(f.map(|f| basis.transform_function(f))),
        v @ (PropertyValue::Rotate(_) | PropertyValue::Scale(_)) => v,
        // `offset-path` keeps its lengths for the painter, like `clip-path`.
        v @ (PropertyValue::OffsetPath(_) | PropertyValue::OffsetRotate(_)) => v,
        PropertyValue::OffsetDistance(v) => PropertyValue::OffsetDistance(basis.signed_lpc(v)),
        PropertyValue::OffsetPosition(OffsetPosition::Position(v)) => {
            PropertyValue::OffsetPosition(OffsetPosition::Position(basis.css_position(v)))
        }
        PropertyValue::OffsetAnchor(OffsetAnchor::Position(v)) => {
            PropertyValue::OffsetAnchor(OffsetAnchor::Position(basis.css_position(v)))
        }
        v @ (PropertyValue::OffsetPosition(_) | PropertyValue::OffsetAnchor(_)) => v,
    }
}
