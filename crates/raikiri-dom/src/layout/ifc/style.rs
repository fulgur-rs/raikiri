//! Checked conversion of raikiri computed values into shodo text input.
//!
//! Every mapping is fail-closed: a value shodo cannot represent is an
//! [`IfcError::Unsupported`], never a silent default. Values that belong to
//! the box tree or to painting (size, position, color, background) are not
//! text input and are ignored here.

use super::error::IfcError;
use crate::node::BoxPropertiesRef;
use raikiri_style::property::{self as p, FontFamilyKind, FontFamilyName};
use raikiri_style::{
    ComputedLengthPercentageOrAuto as LengthOrAuto, ComputedLengthPercentageOrCalc,
    ComputedLetterSpacing, ComputedLineHeight, ComputedPadding, ComputedTabSize,
    ComputedTextIndent, ComputedValues,
};
use shodo::font::FontCollection;
use shodo::geometry::WritingMode;
use shodo::node::{InlineEdgeLengths, InlineEdgePercents, InlineEdgeResolver, InlineEdges, Sides};
use shodo::style::{
    self as s, FontFamily, InlineStyle, LineHeight, LineOptions, ParagraphStyle,
    TextCombineUpright, TextOrientation, TextWrapMode, WhiteSpaceCollapse,
};

macro_rules! same_enum {
    ($name:ident, $value:expr, $node:expr; $($variant:ident),+ $(,)?) => {
        match $value {
            $(p::$name::$variant => Ok(s::$name::$variant),)+
            _ => Err(IfcError::Unsupported {
                node: $node,
                reason: concat!(stringify!($name), " value is not represented by shodo"),
            }),
        }
    };
}

pub(crate) fn map_text_orientation(
    value: p::TextOrientation,
) -> Result<TextOrientation, &'static str> {
    match value {
        p::TextOrientation::Mixed => Ok(TextOrientation::Mixed),
        p::TextOrientation::Upright => Ok(TextOrientation::Upright),
        p::TextOrientation::Sideways => Ok(TextOrientation::Sideways),
        _ => Err("text-orientation is not represented by shodo"),
    }
}

pub(crate) fn map_text_combine_upright(
    value: p::TextCombineUpright,
) -> Result<TextCombineUpright, &'static str> {
    match value {
        p::TextCombineUpright::None => Ok(TextCombineUpright::None),
        p::TextCombineUpright::All => Ok(TextCombineUpright::All),
        _ => Err("text-combine-upright is not represented by shodo"),
    }
}

/// The paint offset of a `position: relative` box whose insets are all
/// lengths: `left` over `-right`, `top` over `-bottom` (CSS 2.1 9.4.3). `None`
/// when an inset is a percentage or `calc()`, or the box has a `z-index`
/// (which makes a stacking context); the projection refuses such a box. A
/// box that is not relative has no offset.
#[doc(hidden)]
pub fn relative_offset(cv: &ComputedValues) -> Option<(f32, f32)> {
    if cv.position != p::PositionValue::Relative {
        return Some((0.0, 0.0));
    }
    if cv.z_index != p::ZIndexValue::Auto {
        return None;
    }
    // `Ok(Some(px))` for a length, `Ok(None)` for `auto`, `Err` for a
    // percentage or calc().
    let inset = |value: &LengthOrAuto| match value {
        LengthOrAuto::Auto => Ok(None),
        LengthOrAuto::Px(px) => Ok(Some(*px)),
        _ => Err(()),
    };
    let (left, right, top, bottom) = (
        inset(&cv.left).ok()?,
        inset(&cv.right).ok()?,
        inset(&cv.top).ok()?,
        inset(&cv.bottom).ok()?,
    );
    let dx = left.or(right.map(|r| -r)).unwrap_or(0.0);
    let dy = top.or(bottom.map(|b| -b)).unwrap_or(0.0);
    Some((dx, dy))
}

/// The insets of a `position: relative` inline element of a paragraph laid
/// out by the inline engine. A `z-index` is drawn in the paragraph's order
/// instead of as a stacking context of its own.
///
/// A percentage refers to the size of the containing block (CSS 2.1 §9.3.2),
/// the root's content box, which is not known when the paragraph is
/// projected; [`Self::offset`] takes it once layout knows it. A percentage in
/// `top` or `bottom` against a height that is not definite counts as `auto`
/// (CSS 2.1 §10.5). When both `left` and `right` apply, the one at the end
/// of the containing block's line is ignored (CSS 2.1 §9.4.3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InlineRelativeInsets {
    left: Option<InsetTerms>,
    right: Option<InsetTerms>,
    top: Option<InsetTerms>,
    bottom: Option<InsetTerms>,
}

/// The terms of a non-`auto` inset: a length plus, for a percentage or a
/// calc() with a percentage, a percentage of the containing block.
#[derive(Clone, Copy, Debug, PartialEq)]
struct InsetTerms {
    px: f32,
    percent: Option<f32>,
}

impl InsetTerms {
    /// The used value against `basis`, or `None` (`auto`) when the inset
    /// has a percentage and the basis is not definite.
    fn resolve(self, basis: Option<f32>) -> Option<f32> {
        match self.percent {
            None => Some(self.px),
            // Scale the percentage first so a large one does not overflow.
            Some(percent) => basis.map(|basis| self.px + basis * (percent / 100.0)),
        }
    }
}

impl InlineRelativeInsets {
    /// The insets of `cv`, or `None` when the box is not relatively
    /// positioned.
    #[cfg(test)]
    pub(crate) fn of(cv: &ComputedValues) -> Option<Self> {
        Self::of_box(cv, BoxPropertiesRef::from_computed(cv))
    }

    pub(crate) fn of_box(cv: &ComputedValues, properties: BoxPropertiesRef<'_>) -> Option<Self> {
        if properties.position() != &p::PositionValue::Relative {
            return None;
        }
        let terms = |value: &LengthOrAuto| match value {
            LengthOrAuto::Px(px) => Some(InsetTerms {
                px: *px,
                percent: None,
            }),
            LengthOrAuto::Percent(percent) => Some(InsetTerms {
                px: 0.0,
                percent: Some(*percent),
            }),
            LengthOrAuto::Calc(calc) => Some(InsetTerms {
                px: calc.px,
                percent: Some(calc.percent),
            }),
            // Insets retain their existing affine-only grammar.
            LengthOrAuto::Math(_)
            | LengthOrAuto::Auto
            | LengthOrAuto::MinContent
            | LengthOrAuto::MaxContent
            | LengthOrAuto::FitContent
            | LengthOrAuto::FitContentOf(_)
            | LengthOrAuto::Stretch => None,
        };
        Some(Self {
            left: terms(&cv.left),
            right: terms(&cv.right),
            top: terms(&cv.top),
            bottom: terms(&cv.bottom),
        })
    }

    /// Whether the offset depends on the containing block's size.
    pub(crate) fn has_percentage(&self) -> bool {
        [self.left, self.right, self.top, self.bottom]
            .into_iter()
            .flatten()
            .any(|terms| terms.percent.is_some())
    }

    /// Whether the offset depends on the containing block: its size, for a
    /// percentage, or its writing mode, when opposing insets both apply.
    pub(crate) fn depends_on_containing_block(&self) -> bool {
        self.has_percentage()
            || (self.left.is_some() && self.right.is_some())
            || (self.top.is_some() && self.bottom.is_some())
    }

    /// The paint offset against a horizontal containing block `width` wide
    /// and, when it is definite, `height` high; see [`Self::offset_in`].
    pub(crate) fn offset(&self, width: f32, height: Option<f32>, rtl: bool) -> (f32, f32) {
        self.offset_in(width, height, WritingMode::HorizontalTb, rtl)
    }

    /// The paint offset against a containing block `width` wide and, when it
    /// is definite, `height` high, with the writing `mode` and direction
    /// `rtl`: when opposing insets both apply, the one on the containing
    /// block's end side is ignored (CSS Position 3 §3.3).
    pub(crate) fn offset_in(
        &self,
        width: f32,
        height: Option<f32>,
        mode: WritingMode,
        rtl: bool,
    ) -> (f32, f32) {
        let (right_wins, bottom_wins) = inset_precedence(mode, rtl);
        let finite = |value: f32| if value.is_finite() { value } else { 0.0 };
        let left = self.left.and_then(|terms| terms.resolve(Some(width)));
        let right = self
            .right
            .and_then(|terms| terms.resolve(Some(width)))
            .map(|right| -right);
        let dx = if right_wins {
            right.or(left)
        } else {
            left.or(right)
        }
        .unwrap_or(0.0);
        let top = self.top.and_then(|terms| terms.resolve(height));
        let bottom = self
            .bottom
            .and_then(|terms| terms.resolve(height))
            .map(|bottom| -bottom);
        let dy = if bottom_wins {
            bottom.or(top)
        } else {
            top.or(bottom)
        }
        .unwrap_or(0.0);
        (finite(dx), finite(dy))
    }
}

/// Whether `right` wins over `left`, and `bottom` over `top`, when both of a
/// pair apply in a containing block with the writing `mode` and direction
/// `rtl`: the inset on the start side of each axis wins (CSS Position 3
/// §3.3).
pub(crate) fn inset_precedence(mode: WritingMode, rtl: bool) -> (bool, bool) {
    match mode {
        WritingMode::HorizontalTb => (rtl, false),
        WritingMode::VerticalRl | WritingMode::SidewaysRl => (true, rtl),
        WritingMode::VerticalLr => (false, rtl),
        WritingMode::SidewaysLr => (false, !rtl),
    }
}

/// The `font-family` list as shodo families. A generic family shodo does not
/// name is an error.
pub(crate) fn map_font_families(names: &[FontFamilyName]) -> Result<Vec<FontFamily>, &'static str> {
    names
        .iter()
        .map(|family| map_font_family(family).ok_or("generic family is not represented by shodo"))
        .collect()
}

/// One `font-family` entry as a shodo family, or `None` for a generic family
/// shodo does not name.
pub(crate) fn map_font_family(family: &FontFamilyName) -> Option<FontFamily> {
    if family.1 == FontFamilyKind::Named {
        return Some(FontFamily::Named(family.as_str().into()));
    }
    let generic = match family.as_str().to_ascii_lowercase().as_str() {
        "serif" => s::GenericFamily::Serif,
        "sans-serif" => s::GenericFamily::SansSerif,
        "monospace" => s::GenericFamily::Monospace,
        "cursive" => s::GenericFamily::Cursive,
        "fantasy" => s::GenericFamily::Fantasy,
        "system-ui" => s::GenericFamily::SystemUi,
        // shodo names six generic families; the others take the
        // nearest of those (CSS Fonts 4, 4.2: a UA may map a
        // generic family it does not distinguish to another).
        "ui-serif" | "math" | "fangsong" => s::GenericFamily::Serif,
        "ui-sans-serif" | "ui-rounded" | "emoji" => s::GenericFamily::SansSerif,
        "ui-monospace" => s::GenericFamily::Monospace,
        _ => return None,
    };
    Some(FontFamily::Generic(generic))
}

/// The line height the inline engine lays lines out with for a computed
/// `line-height`.
pub(crate) fn line_height_of(value: &ComputedLineHeight) -> LineHeight {
    match value {
        ComputedLineHeight::Normal => LineHeight::Normal,
        ComputedLineHeight::Number(value) => LineHeight::Number(*value),
        ComputedLineHeight::Length(value) => LineHeight::Px(value.0),
    }
}

/// Letter and word spacing passed to Shodo, in CSS pixels.
pub(crate) fn used_glyph_spacing(cv: &ComputedValues) -> (f32, f32) {
    // The used letter spacing already resolves its percentage against the
    // element's font size.
    let letter = cv.letter_spacing.px();
    let (absolute, percent) = match cv.word_spacing_computed {
        ComputedLetterSpacing::Px(px) => (px, 0.0),
        ComputedLetterSpacing::Percent(percent) => (0.0, percent),
        ComputedLetterSpacing::Calc(value) => (value.px, value.percent),
    };
    // CSS word-spacing percentages use the font size rather than the space advance.
    (letter, absolute + cv.font_size.0 * percent / 100.0)
}

/// Text style of one element (or of the paragraph root).
///
/// `lang` is left unset; the caller fills it from the document.
pub(crate) fn inline_style(
    cv: &ComputedValues,
    node: usize,
    _fonts: &FontCollection,
) -> Result<InlineStyle, IfcError> {
    let unsupported = |reason: &'static str| IfcError::Unsupported { node, reason };
    let (letter_spacing, word_spacing) = used_glyph_spacing(cv);
    let line_height = line_height_of(&cv.line_height);

    // The effective values already follow the winning declaration, whether it
    // was the legacy `white-space` keyword or a longhand.
    let white_space_collapse = match cv.effective_white_space_collapse {
        p::WhiteSpaceCollapse::Collapse => WhiteSpaceCollapse::Collapse,
        p::WhiteSpaceCollapse::Preserve => WhiteSpaceCollapse::Preserve,
        p::WhiteSpaceCollapse::PreserveBreaks => WhiteSpaceCollapse::PreserveBreaks,
        p::WhiteSpaceCollapse::PreserveSpaces => WhiteSpaceCollapse::PreserveSpaces,
        p::WhiteSpaceCollapse::BreakSpaces => WhiteSpaceCollapse::BreakSpaces,
        // `discard` (CSS Text 4) drops every white space character; shodo has
        // no such mode, so its white space is collapsed as for `collapse`.
        p::WhiteSpaceCollapse::Discard => WhiteSpaceCollapse::Collapse,
        _ => {
            return Err(unsupported(
                "white-space-collapse is not represented by shodo",
            ));
        }
    };
    let text_wrap_mode = match cv.effective_text_wrap_mode {
        p::TextWrapMode::Wrap => TextWrapMode::Wrap,
        p::TextWrapMode::Nowrap => TextWrapMode::NoWrap,
        _ => return Err(unsupported("text-wrap-mode is not represented by shodo")),
    };

    let font_style = match cv.font_style {
        p::FontStyle::Normal => s::FontStyle::Normal,
        p::FontStyle::Italic => s::FontStyle::Italic,
        p::FontStyle::Oblique => s::FontStyle::Oblique(14.0),
        _ => return Err(unsupported("font-style is not represented by shodo")),
    };
    let font_kerning = same_enum!(FontKerning, cv.font_kerning, node; Auto, Normal, None)?;
    let font_synthesis = s::FontSynthesis {
        weight: cv.font_synthesis.weight,
        style: match cv.font_synthesis.style {
            p::FontSynthesisStyle::None => false,
            p::FontSynthesisStyle::Auto => true,
            p::FontSynthesisStyle::ObliqueOnly => matches!(font_style, s::FontStyle::Oblique(_)),
            _ => return Err(unsupported("font-synthesis is not represented by shodo")),
        },
        small_caps: cv.font_synthesis.small_caps,
    };
    let font_variant_ligatures = match cv.font_variant_ligatures {
        p::FontVariantLigatures::Normal => s::FontVariantLigatures::default(),
        p::FontVariantLigatures::None => s::FontVariantLigatures {
            none: true,
            ..Default::default()
        },
        p::FontVariantLigatures::CommonLigatures => s::FontVariantLigatures {
            common: Some(true),
            ..Default::default()
        },
        p::FontVariantLigatures::NoCommonLigatures => s::FontVariantLigatures {
            common: Some(false),
            ..Default::default()
        },
        p::FontVariantLigatures::DiscretionaryLigatures => s::FontVariantLigatures {
            discretionary: Some(true),
            ..Default::default()
        },
        p::FontVariantLigatures::NoDiscretionaryLigatures => s::FontVariantLigatures {
            discretionary: Some(false),
            ..Default::default()
        },
        p::FontVariantLigatures::HistoricalLigatures => s::FontVariantLigatures {
            historical: Some(true),
            ..Default::default()
        },
        p::FontVariantLigatures::NoHistoricalLigatures => s::FontVariantLigatures {
            historical: Some(false),
            ..Default::default()
        },
        p::FontVariantLigatures::Contextual => s::FontVariantLigatures {
            contextual: Some(true),
            ..Default::default()
        },
        p::FontVariantLigatures::NoContextual => s::FontVariantLigatures {
            contextual: Some(false),
            ..Default::default()
        },
        _ => {
            return Err(unsupported(
                "font-variant-ligatures is not represented by shodo",
            ));
        }
    };
    let font_variant_caps = same_enum!(
        FontVariantCaps, cv.font_variant_caps, node;
        Normal, SmallCaps, AllSmallCaps, PetiteCaps, AllPetiteCaps, Unicase, TitlingCaps
    )?;
    let font_variant_position =
        same_enum!(FontVariantPosition, cv.font_variant_position, node; Normal, Sub, Super)?;
    let font_optical_sizing = match cv.font_optical_sizing {
        p::FontOpticalSizing::Auto => true,
        p::FontOpticalSizing::None => false,
        _ => {
            return Err(unsupported(
                "font-optical-sizing is not represented by shodo",
            ));
        }
    };
    let font_variant_numeric = s::FontVariantNumeric {
        lining_nums: cv.font_variant_numeric.lining_nums,
        oldstyle_nums: cv.font_variant_numeric.oldstyle_nums,
        proportional_nums: cv.font_variant_numeric.proportional_nums,
        tabular_nums: cv.font_variant_numeric.tabular_nums,
        diagonal_fractions: cv.font_variant_numeric.diagonal_fractions,
        stacked_fractions: cv.font_variant_numeric.stacked_fractions,
        ordinal: cv.font_variant_numeric.ordinal,
        slashed_zero: cv.font_variant_numeric.slashed_zero,
    };
    let font_variant_east_asian = s::FontVariantEastAsian {
        variant: cv
            .font_variant_east_asian
            .variant
            .map(|value| {
                same_enum!(
                    FontVariantEastAsianVariant, value, node;
                    Jis78, Jis83, Jis90, Jis04, Simplified, Traditional
                )
            })
            .transpose()?,
        width: cv
            .font_variant_east_asian
            .width
            .map(|value| {
                same_enum!(
                    FontVariantEastAsianWidth, value, node;
                    FullWidth, ProportionalWidth
                )
            })
            .transpose()?,
        ruby: cv.font_variant_east_asian.ruby,
    };
    let font_variations = match &cv.font_variation_settings {
        p::FontVariationSettings::Normal => Vec::new(),
        p::FontVariationSettings::Settings(values) => values
            .iter()
            .map(|value| {
                let tag = value
                    .tag
                    .as_bytes()
                    .try_into()
                    .map_err(|_| unsupported("font axis tag must have four bytes"))?;
                Ok(s::FontVariation {
                    tag,
                    value: value.value,
                })
            })
            .collect::<Result<Vec<_>, IfcError>>()?,
        _ => {
            return Err(unsupported(
                "font-variation-settings is not represented by shodo",
            ));
        }
    };
    let font_features = match &cv.font_feature_settings {
        p::FontFeatureSettings::Normal => Vec::new(),
        p::FontFeatureSettings::Features(values) => values
            .iter()
            .map(|value| s::FontFeature {
                tag: value.tag,
                value: value.value,
            })
            .collect(),
        _ => {
            return Err(unsupported(
                "font-feature-settings is not represented by shodo",
            ));
        }
    };
    // `math-auto` only changes single-letter MathML identifiers, which are
    // not laid out as paragraph text here: no transform.
    let text_transform = if cv.text_transform == p::TextTransform::MathAuto {
        Ok(s::TextTransform::None)
    } else {
        same_enum!(
            TextTransform, cv.text_transform, node;
            None, Capitalize, Uppercase, Lowercase, FullWidth, FullSizeKana,
            CapitalizeFullWidth, UppercaseFullWidth, LowercaseFullWidth,
            CapitalizeFullSizeKana, UppercaseFullSizeKana, LowercaseFullSizeKana,
            FullWidthFullSizeKana, CapitalizeFullWidthFullSizeKana,
            UppercaseFullWidthFullSizeKana, LowercaseFullWidthFullSizeKana
        )
    }?;
    let direction = match cv.direction {
        p::Direction::Ltr => shodo::geometry::Direction::Ltr,
        p::Direction::Rtl => shodo::geometry::Direction::Rtl,
        _ => return Err(unsupported("direction is not represented by shodo")),
    };
    let unicode_bidi = same_enum!(
        UnicodeBidi, cv.unicode_bidi, node;
        Normal, Embed, Isolate, BidiOverride, IsolateOverride, Plaintext
    )?;
    let vertical_align = match cv.vertical_align {
        p::VerticalAlign::Baseline => s::VerticalAlign::Baseline,
        p::VerticalAlign::Sub => s::VerticalAlign::Sub,
        p::VerticalAlign::Super => s::VerticalAlign::Super,
        p::VerticalAlign::Middle => s::VerticalAlign::Middle,
        p::VerticalAlign::TextTop => s::VerticalAlign::TextTop,
        p::VerticalAlign::TextBottom => s::VerticalAlign::TextBottom,
        p::VerticalAlign::Top => s::VerticalAlign::Top,
        p::VerticalAlign::Bottom => s::VerticalAlign::Bottom,
        p::VerticalAlign::Length(p::Length::Px(value)) => s::VerticalAlign::Length(value),
        // The cascade absolutizes lengths; an `em` left over is taken
        // against the element's own font size.
        p::VerticalAlign::Length(p::Length::Em(value)) => {
            s::VerticalAlign::Length(value * cv.font_size.0)
        }
        // A percentage refers to the element's own `line-height` (CSS 2.1
        // 10.8.1); `normal` is taken as 1.2 times the font size.
        p::VerticalAlign::Calc(calc) => {
            let line_height = match cv.line_height {
                ComputedLineHeight::Normal => 1.2 * cv.font_size.0,
                ComputedLineHeight::Number(value) => value * cv.font_size.0,
                ComputedLineHeight::Length(value) => value.0,
            };
            s::VerticalAlign::Length(calc.px + calc.percent / 100.0 * line_height)
        }
        // Other units are absolutized by the cascade; one that is not
        // shifts by nothing.
        p::VerticalAlign::Length(_) => s::VerticalAlign::Baseline,
        _ => return Err(unsupported("vertical-align is not represented by shodo")),
    };
    let line_break =
        same_enum!(LineBreak, cv.line_break, node; Auto, Loose, Normal, Strict, Anywhere)?;
    let (word_break, overflow_wrap) = match cv.word_break {
        // shodo models the legacy keyword directly, including its anywhere
        // min-content sizing behavior, while retaining the authored longhand.
        p::WordBreak::BreakWord => (
            s::WordBreak::BreakWord,
            same_enum!(OverflowWrap, cv.overflow_wrap, node; Normal, BreakWord, Anywhere)?,
        ),
        word_break => (
            same_enum!(WordBreak, word_break, node; Normal, BreakAll, KeepAll, Manual, AutoPhrase)?,
            same_enum!(OverflowWrap, cv.overflow_wrap, node; Normal, BreakWord, Anywhere)?,
        ),
    };
    let hyphens = same_enum!(Hyphens, cv.hyphens, node; None, Manual, Auto)?;
    let hyphenate_character = match &cv.hyphenate_character {
        p::HyphenateCharacter::Auto => None,
        p::HyphenateCharacter::String(value) => Some(value.to_string()),
        _ => {
            return Err(unsupported(
                "hyphenate-character is not represented by shodo",
            ));
        }
    };
    let tab_size = match cv.tab_size {
        ComputedTabSize::Number(value) => s::TabSize::Spaces(value),
        ComputedTabSize::Length(value) => s::TabSize::Px(value.0),
    };
    let text_autospace = match cv.text_autospace {
        // `auto` behaves like `normal`.
        p::TextAutospace::Normal | p::TextAutospace::Auto => s::TextAutospace::Normal,
        p::TextAutospace::NoAutospace => s::TextAutospace::NoAutospace,
        // shodo has no per-class switches: a custom set that spaces
        // ideographs next to letters or numbers is taken as `normal`, one
        // that does not as `no-autospace`.
        p::TextAutospace::Custom {
            ideograph_alpha,
            ideograph_numeric,
            ..
        } => {
            if ideograph_alpha || ideograph_numeric {
                s::TextAutospace::Normal
            } else {
                s::TextAutospace::NoAutospace
            }
        }
        _ => return Err(unsupported("text-autospace is not represented by shodo")),
    };
    let text_spacing_trim = same_enum!(
        TextSpacingTrim, cv.text_spacing_trim, node;
        Normal, SpaceAll, TrimStart, SpaceFirst, TrimBoth, TrimAll, Auto
    )?;
    let word_space_transform = same_enum!(
        WordSpaceTransform, cv.word_space_transform, node;
        None, Space, IdeographicSpace, SpaceAutoPhrase, IdeographicSpaceAutoPhrase
    )?;
    let box_decoration_break =
        same_enum!(BoxDecorationBreak, cv.box_decoration_break, node; Slice, Clone)?;
    let text_orientation = map_text_orientation(cv.text_orientation).map_err(unsupported)?;
    let text_combine_upright =
        map_text_combine_upright(cv.text_combine_upright).map_err(unsupported)?;

    let font_families = map_font_families(&cv.font_family).map_err(unsupported)?;

    Ok(InlineStyle {
        font_families,
        font_size: cv.font_size.0,
        font_weight: cv.font_weight,
        font_style,
        font_kerning,
        font_synthesis,
        font_variant_ligatures,
        font_variant_caps,
        font_variant_position,
        font_variant_numeric,
        font_variant_east_asian,
        font_optical_sizing,
        font_variations,
        font_features,
        line_height,
        letter_spacing,
        word_spacing,
        word_spacing_percent: 0.0,
        white_space_collapse,
        text_wrap_mode,
        line_break,
        word_break,
        overflow_wrap,
        hyphens,
        hyphenate_character,
        text_transform,
        tab_size,
        text_autospace,
        text_spacing_trim,
        word_space_transform,
        vertical_align,
        direction,
        unicode_bidi,
        text_orientation,
        text_combine_upright,
        hanging_punctuation: Some(hanging_punctuation(cv.hanging_punctuation, node)?),
        text_emphasis: text_emphasis(cv),
        text_box_edge: text_box_edge(cv.text_box_edge),
        box_decoration_break,
        ..Default::default()
    })
}

/// The engine's trim metrics for the computed `text-box-edge` (CSS Inline 3
/// §4.2). `auto` and `ideographic-ink`, which has no ink bounds here, trim as
/// `text` and `ideographic`.
fn text_box_edge(edge: p::TextBoxEdge) -> s::TextBoxEdge {
    let metric = |edge: p::TextEdge| match edge {
        p::TextEdge::Ideographic | p::TextEdge::IdeographicInk => s::TextEdge::Ideographic,
        p::TextEdge::Alphabetic => s::TextEdge::Alphabetic,
        p::TextEdge::Cap => s::TextEdge::Cap,
        p::TextEdge::Ex => s::TextEdge::Ex,
        _ => s::TextEdge::Text,
    };
    match edge {
        p::TextBoxEdge::Edges { over, under } => s::TextBoxEdge {
            over: metric(over),
            under: metric(under),
        },
        _ => s::TextBoxEdge::default(),
    }
}

/// The engine's emphasis marks for the computed `text-emphasis-style` and
/// `text-emphasis-position` (CSS Text Decoration 3 §3.1, §3.3). `none`, an
/// empty string and a keyword this engine does not know yet produce no marks.
/// The engine lays the marks out; the painter draws them.
fn text_emphasis(cv: &ComputedValues) -> Option<s::TextEmphasis> {
    let (shape, filled) = match &cv.text_emphasis_style {
        p::TextEmphasisStyle::None => return None,
        p::TextEmphasisStyle::Shape { fill, shape } => {
            let shape = match shape {
                p::TextEmphasisShape::Dot => s::TextEmphasisShape::Dot,
                p::TextEmphasisShape::Circle => s::TextEmphasisShape::Circle,
                p::TextEmphasisShape::DoubleCircle => s::TextEmphasisShape::DoubleCircle,
                p::TextEmphasisShape::Triangle => s::TextEmphasisShape::Triangle,
                p::TextEmphasisShape::Sesame => s::TextEmphasisShape::Sesame,
                _ => return None, // cov:ignore: every current shape is matched above.
            };
            (shape, *fill == p::TextEmphasisFill::Filled)
        }
        // A string mark uses its first character.
        p::TextEmphasisStyle::String(text) => {
            (s::TextEmphasisShape::Custom(text.chars().next()?), true)
        }
        // A fill-only value is resolved to a shape before computed style.
        _ => return None, // cov:ignore: every computed style is matched above.
    };
    let (over, right) = match cv.text_emphasis_position {
        p::TextEmphasisPosition::Position {
            vertical,
            horizontal,
        } => (
            vertical == p::TextEmphasisVEdge::Over,
            horizontal != Some(p::TextEmphasisHEdge::Left),
        ),
        // `auto` is `over right` until the content language is known; see
        // `resolve_auto_emphasis_position`.
        _ => (true, true),
    };
    let position = match (over, right) {
        (true, true) => s::TextEmphasisPosition::OverRight,
        (false, true) => s::TextEmphasisPosition::UnderRight,
        (true, false) => s::TextEmphasisPosition::OverLeft,
        (false, false) => s::TextEmphasisPosition::UnderLeft,
    };
    Some(s::TextEmphasis {
        shape,
        filled,
        position,
    })
}

/// Whether the lines of a block container with style `cv` end in an ellipsis
/// where they overflow it: `text-overflow: ellipsis` takes effect only when
/// the inline axis overflow is not `visible` (CSS Overflow 3 §5.1). The
/// inline axis is the vertical one in vertical and sideways writing modes.
pub(crate) fn ends_in_ellipsis(cv: &ComputedValues) -> bool {
    let inline_overflow = if cv.cssom_writing_mode.is_vertical() {
        cv.overflow.y
    } else {
        cv.overflow.x
    };
    cv.text_overflow == p::TextOverflowValue::Ellipsis
        && inline_overflow != p::OverflowValue::Visible
}

/// The `line-clamp` that applies to the lines of a block container with
/// style `cv`. The legacy `-webkit-line-clamp: <integer>` applies only to a
/// `display: -webkit-box` (or `-webkit-inline-box`) container with
/// `-webkit-box-orient: vertical` (CSS Overflow 4 §4.3), where it clamps like
/// `line-clamp: <integer>`. Those displays compute to `flow-root` and
/// `inline-block` here, so those stand in for them.
pub(crate) fn effective_line_clamp(cv: &ComputedValues) -> p::LineClamp {
    match cv.line_clamp {
        p::LineClamp::WebkitLegacy { count }
            if cv.webkit_box_orient == p::WebkitBoxOrient::Vertical
                && matches!(
                    cv.display,
                    p::DisplayValue::FlowRoot | p::DisplayValue::InlineBlock
                ) =>
        {
            p::LineClamp::Lines {
                count,
                ellipsis: true,
            }
        }
        clamp => clamp,
    }
}

/// Resolve `text-emphasis-position: auto` against the content language:
/// marks go under horizontal Chinese text and over right otherwise
/// (CSS Text Decoration 4 §3.4). Vertical text keeps them on the right.
pub(crate) fn resolve_auto_emphasis_position(cv: &ComputedValues, inline: &mut s::InlineStyle) {
    if !matches!(cv.text_emphasis_position, p::TextEmphasisPosition::Auto)
        || matches!(
            cv.cssom_writing_mode,
            p::WritingMode::VerticalRl | p::WritingMode::VerticalLr
        )
    {
        return;
    }
    let chinese = inline
        .lang
        .as_deref()
        .is_some_and(|lang| lang == "zh" || lang.starts_with("zh-"));
    if let (true, Some(emphasis)) = (chinese, inline.text_emphasis.as_mut()) {
        emphasis.position = s::TextEmphasisPosition::UnderRight;
    }
}

/// The shodo hanging-punctuation flags of a computed `hanging-punctuation`
/// (CSS Text 3 §8.2.1). Shodo applies an inline box's value in place of the
/// paragraph's, so `none` maps to the empty set rather than to "inherit".
fn hanging_punctuation(
    value: p::HangingPunctuation,
    node: usize,
) -> Result<s::HangingPunctuation, IfcError> {
    Ok(match value {
        p::HangingPunctuation::None
        | p::HangingPunctuation::First
        | p::HangingPunctuation::Last
        | p::HangingPunctuation::ForceEnd
        | p::HangingPunctuation::AllowEnd
        | p::HangingPunctuation::FirstLast
        | p::HangingPunctuation::FirstForceEnd
        | p::HangingPunctuation::FirstAllowEnd
        | p::HangingPunctuation::ForceEndLast
        | p::HangingPunctuation::AllowEndLast
        | p::HangingPunctuation::FirstForceEndLast
        | p::HangingPunctuation::FirstAllowEndLast => s::HangingPunctuation {
            first: value.first(),
            last: value.last(),
            force_end: value.force_end(),
            allow_end: value.allow_end(),
        },
        // `HangingPunctuation` is `#[non_exhaustive]` across crates; a value
        // added later stays out of the paragraph until it is mapped here.
        // cov:ignore: every current variant is matched above.
        _ => {
            return Err(IfcError::Unsupported {
                node,
                reason: "hanging-punctuation is not represented by shodo",
            });
        }
    })
}

/// Paragraph-level style for a block root.
pub(crate) fn paragraph_style(
    cv: &ComputedValues,
    node: usize,
    mut root: InlineStyle,
) -> Result<ParagraphStyle, IfcError> {
    // `embed` and `isolate` only act on inline boxes (CSS Writing Modes 4
    // §2.2), so a block root keeps its content in the paragraph's own
    // embedding. Dropping them here also keeps a block that only carries
    // `[dir]` or the UA `unicode-bidi: isolate` rules off the bidi pass.
    if matches!(
        root.unicode_bidi,
        s::UnicodeBidi::Embed | s::UnicodeBidi::Isolate
    ) {
        root.unicode_bidi = s::UnicodeBidi::Normal;
    }
    Ok(ParagraphStyle {
        writing_mode: shodo_writing_mode(cv.cssom_writing_mode, node)?,
        direction: root.direction,
        unicode_bidi_plaintext: root.unicode_bidi == s::UnicodeBidi::Plaintext,
        root,
        ..ParagraphStyle::default()
    })
}

pub(crate) fn shodo_writing_mode(
    mode: p::WritingMode,
    node: usize,
) -> Result<WritingMode, IfcError> {
    match mode {
        p::WritingMode::HorizontalTb => Ok(WritingMode::HorizontalTb),
        p::WritingMode::VerticalRl => Ok(WritingMode::VerticalRl),
        p::WritingMode::VerticalLr => Ok(WritingMode::VerticalLr),
        p::WritingMode::SidewaysRl => Ok(WritingMode::SidewaysRl),
        p::WritingMode::SidewaysLr => Ok(WritingMode::SidewaysLr),
        _ => Err(IfcError::Unsupported {
            node,
            reason: "writing-mode is not represented by the inline path",
        }),
    }
}

/// Line-level options of a block root. The raw `text-indent` is returned next
/// to them because its length needs the containing block's width; the options
/// carry a zero length until the caller resolves it.
pub(crate) fn line_options(
    cv: &ComputedValues,
    node: usize,
    _fonts: &FontCollection,
) -> Result<(LineOptions, ComputedTextIndent), IfcError> {
    let unsupported = |reason: &'static str| IfcError::Unsupported { node, reason };
    let indent = cv.text_indent;
    let text_align = match cv.text_align {
        p::TextAlign::Start => s::TextAlign::Start,
        p::TextAlign::End => s::TextAlign::End,
        p::TextAlign::Left => s::TextAlign::Left,
        p::TextAlign::Right => s::TextAlign::Right,
        p::TextAlign::Center | p::TextAlign::InternalCenter => s::TextAlign::Center,
        p::TextAlign::Justify => s::TextAlign::Justify,
        p::TextAlign::JustifyAll => s::TextAlign::JustifyAll,
        _ => return Err(unsupported("text-align needs the parent's resolved value")),
    };
    // `match-parent` is left to the paragraph's `text-align`, as `auto` does.
    let text_align_last = if cv.text_align_last == p::TextAlignLast::MatchParent {
        Ok(s::TextAlignLast::Auto)
    } else {
        same_enum!(
            TextAlignLast, cv.text_align_last, node;
            Auto, Start, End, Left, Right, Center, Justify
        )
    }?;
    // `distribute` is the legacy name of `inter-character` (CSS Text 3, 7.4).
    let text_justify = if cv.text_justify == p::TextJustify::Distribute {
        Ok(s::TextJustify::InterCharacter)
    } else {
        same_enum!(TextJustify, cv.text_justify, node; Auto, None, InterWord, InterCharacter)
    }?;
    let text_wrap_style =
        same_enum!(TextWrapStyle, cv.text_wrap_style, node; Auto, Balance, Pretty, Stable)?;
    let text_group_align = same_enum!(
        TextGroupAlign, cv.text_group_align, node;
        None, Start, End, Left, Right, Center
    )?; // cov:ignore: the cascade has no text-group-align value outside these six.
    Ok((
        LineOptions {
            text_align,
            text_align_last,
            text_justify,
            text_wrap_style,
            text_group_align,
            text_box_trim: text_box_trim(cv.text_box_trim),
            hanging_punctuation: hanging_punctuation(cv.hanging_punctuation, node)?,
            text_indent: s::TextIndent {
                length: 0.0,
                hanging: cv.text_indent_hanging,
                each_line: cv.text_indent_each_line,
            },
            ..Default::default()
        },
        indent,
    ))
}

/// The engine's line trimming for a block container's own `text-box-trim`.
fn text_box_trim(trim: p::TextBoxTrim) -> s::TextBoxTrim {
    super::text_box_trim::engine_trim(trim.trims_start(), trim.trims_end())
}

/// Inline-box edges as logical sides: the absolute px parts, and the
/// percentage parts as fractions of the containing block's inline size,
/// which only line layout knows (`calc(10% + 4px)` is `4.0` and `0.1`).
pub(crate) fn inline_edges(
    cv: &ComputedValues,
    _node: usize,
    _fonts: &FontCollection,
) -> Result<(InlineEdges, InlineEdgePercents), IfcError> {
    let padding = |value: &ComputedPadding| {
        let (px, percent) = match value {
            ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Px(value)) => {
                return (*value, 0.0);
            }
            ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Percent(percent)) => {
                (0.0, percent / 100.0)
            }
            ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Calc(calc)) => {
                (calc.px, calc.percent / 100.0)
            }
            // As for a comparison margin below, the percentages resolve
            // against zero here and `ComparisonEdges` adds the rest.
            ComputedPadding::Math(_) => return (value.resolve(0.0), 0.0),
        };
        // A calc() sum can go negative; padding cannot. With a percentage
        // the sum is only known against the basis, where the engine clamps
        // it.
        if percent == 0.0 {
            (px.max(0.0), 0.0)
        } else {
            (px, percent)
        }
    };
    let margin = |value: &LengthOrAuto| match value {
        LengthOrAuto::Px(value) => (*value, 0.0),
        LengthOrAuto::Percent(percent) => (0.0, percent / 100.0),
        LengthOrAuto::Calc(calc) => (calc.px, calc.percent / 100.0),
        // A comparison is no linear `px + percent` edge. Count it at a
        // percentage basis of zero here, which is also its value for the
        // intrinsic sizes (CSS Sizing 3 §5.2.1); `ComparisonEdges`
        // adds how much more it is at the containing block's inline size.
        LengthOrAuto::Math(math) => (math.resolve(0.0), 0.0),
        // `auto` inline margins are zero (CSS 2.1 §10.3.1).
        LengthOrAuto::Auto
        | LengthOrAuto::MinContent
        | LengthOrAuto::MaxContent
        | LengthOrAuto::FitContent
        | LengthOrAuto::FitContentOf(_)
        | LengthOrAuto::Stretch => (0.0, 0.0),
    };
    let logical = |top, right, bottom, left| {
        Ok::<_, IfcError>(logical_sides(
            (cv.cssom_writing_mode, cv.direction),
            [top, right, bottom, left],
        ))
    };
    let sides = |top: (f32, f32), right: (f32, f32), bottom: (f32, f32), left: (f32, f32)| {
        Ok::<_, IfcError>((
            logical(top.0, right.0, bottom.0, left.0)?,
            logical(top.1, right.1, bottom.1, left.1)?,
        ))
    };
    let (margin_px, margin_percent) = sides(
        margin(&cv.margin.top),
        margin(&cv.margin.right),
        margin(&cv.margin.bottom),
        margin(&cv.margin.left),
    )?;
    let used_padding = cv.used_padding();
    let (padding_px, padding_percent) = sides(
        padding(&used_padding.top),
        padding(&used_padding.right),
        padding(&used_padding.bottom),
        padding(&used_padding.left),
    )?;
    Ok((
        InlineEdges {
            margin: margin_px,
            padding: padding_px,
            border: logical(
                cv.border.top.width().0,
                cv.border.right.width().0,
                cv.border.bottom.width().0,
                cv.border.left.width().0,
            )?,
        },
        InlineEdgePercents {
            margin: margin_percent,
            padding: padding_percent,
        },
    ))
}

/// Physical edge values (top, right, bottom, left) as logical sides in a
/// writing mode and direction.
fn logical_sides(
    (mode, direction): (p::WritingMode, p::Direction),
    [top, right, bottom, left]: [f32; 4],
) -> Sides {
    let writing_mode = match mode {
        p::WritingMode::VerticalRl | p::WritingMode::SidewaysRl => WritingMode::VerticalRl,
        p::WritingMode::VerticalLr => WritingMode::VerticalLr,
        p::WritingMode::SidewaysLr => WritingMode::SidewaysLr,
        _ => WritingMode::HorizontalTb,
    };
    match (writing_mode, direction) {
        (WritingMode::HorizontalTb, p::Direction::Rtl) => Sides {
            inline_start: right,
            inline_end: left,
            block_start: top,
            block_end: bottom,
        },
        (WritingMode::VerticalRl, p::Direction::Ltr) => Sides {
            inline_start: top,
            inline_end: bottom,
            block_start: right,
            block_end: left,
        },
        (WritingMode::VerticalRl, p::Direction::Rtl) => Sides {
            inline_start: bottom,
            inline_end: top,
            block_start: right,
            block_end: left,
        },
        (WritingMode::VerticalLr, p::Direction::Ltr) => Sides {
            inline_start: top,
            inline_end: bottom,
            block_start: left,
            block_end: right,
        },
        (WritingMode::VerticalLr, p::Direction::Rtl) => Sides {
            inline_start: bottom,
            inline_end: top,
            block_start: left,
            block_end: right,
        },
        // Sideways-lr runs its lines from bottom to top.
        (WritingMode::SidewaysLr, p::Direction::Ltr) => Sides {
            inline_start: bottom,
            inline_end: top,
            block_start: left,
            block_end: right,
        },
        (WritingMode::SidewaysLr, p::Direction::Rtl) => Sides {
            inline_start: top,
            inline_end: bottom,
            block_start: left,
            block_end: right,
        },
        // Horizontal-tb left to right.
        _ => Sides {
            inline_start: left,
            inline_end: right,
            block_start: top,
            block_end: bottom,
        },
    }
}

/// The inline-box margins and padding that are comparison functions such as
/// `max(3px, 5%)`, which no `px + percent` pair can hold. [`inline_edges`]
/// counts them at a percentage basis of zero; [`Self::lengths`] is how much
/// more they come to at the containing block's inline size.
#[derive(Clone, Debug)]
pub(crate) struct ComparisonEdges(std::sync::Arc<ComparisonSides>);

#[derive(Debug)]
struct ComparisonSides {
    /// Top, right, bottom and left.
    margins: [Option<EdgeMath>; 4],
    paddings: [Option<EdgeMath>; 4],
    mode: (p::WritingMode, p::Direction),
    /// Whether the inline-start and inline-end sides are kept.
    keep: (bool, bool),
}

impl ComparisonEdges {
    /// The comparison edges of `cv`, without the inline-start or inline-end
    /// sides that `keep` rejects; `None` when it has none.
    pub(crate) fn of(cv: &ComputedValues, keep: (bool, bool)) -> Option<Self> {
        let margin = |value: &LengthOrAuto| match value {
            LengthOrAuto::Math(math) => Some(EdgeMath::Margin(math.clone())),
            _ => None,
        };
        let padding = |value: &ComputedPadding| match value {
            ComputedPadding::Math(_) => Some(EdgeMath::Padding(value.clone())),
            ComputedPadding::Linear(_) => None,
        };
        let used_padding = cv.used_padding();
        let sides = ComparisonSides {
            margins: [
                margin(&cv.margin.top),
                margin(&cv.margin.right),
                margin(&cv.margin.bottom),
                margin(&cv.margin.left),
            ],
            paddings: [
                padding(&used_padding.top),
                padding(&used_padding.right),
                padding(&used_padding.bottom),
                padding(&used_padding.left),
            ],
            mode: (cv.cssom_writing_mode, cv.direction),
            keep,
        };
        let any = sides
            .margins
            .iter()
            .chain(&sides.paddings)
            .any(Option::is_some);
        any.then(|| Self(std::sync::Arc::new(sides)))
    }

    /// The logical sides of `values`, without the sides not kept.
    fn logical(&self, values: [f32; 4]) -> Sides {
        let mut sides = logical_sides(self.0.mode, values);
        let kept = |kept: bool, value: f32| if kept { value } else { 0.0 };
        sides.inline_start = kept(self.0.keep.0, sides.inline_start);
        sides.inline_end = kept(self.0.keep.1, sides.inline_end);
        sides
    }

    /// How much more than at a percentage basis of zero the edges come to at
    /// `basis`.
    pub(crate) fn lengths(&self, basis: f32) -> InlineEdgeLengths {
        let delta = |sides: &[Option<EdgeMath>; 4]| {
            self.logical(
                sides
                    .each_ref()
                    .map(|side| side.as_ref().map_or(0.0, |m| m.delta(basis))),
            )
        };
        InlineEdgeLengths {
            margin: delta(&self.0.margins),
            padding: delta(&self.0.paddings),
        }
    }

    /// Whether a margin and whether a padding on an inline side is a
    /// comparison, which may have a size at the containing block's width.
    pub(crate) fn on_inline_sides(&self) -> (bool, bool) {
        let along = |sides: &[Option<EdgeMath>; 4]| {
            let sides = self.logical(
                sides
                    .each_ref()
                    .map(|side| f32::from(u8::from(side.is_some()))),
            );
            sides.inline_start != 0.0 || sides.inline_end != 0.0
        };
        (along(&self.0.margins), along(&self.0.paddings))
    }

    /// The edges as shodo's resolver for the inline box.
    pub(crate) fn resolver(&self) -> InlineEdgeResolver {
        let edges = self.clone();
        InlineEdgeResolver::new(move |basis| edges.lengths(basis))
    }
}

/// A comparison-function edge of an inline box.
#[derive(Debug)]
enum EdgeMath {
    Margin(std::sync::Arc<p::ComputedLengthMath>),
    Padding(ComputedPadding),
}

impl EdgeMath {
    /// How much more the edge comes to at `basis` than at a basis of zero.
    fn delta(&self, basis: f32) -> f32 {
        let value = |basis| match self {
            Self::Margin(math) => math.resolve(basis),
            Self::Padding(padding) => padding.resolve(basis),
        };
        value(basis) - value(0.0)
    }
}

#[cfg(test)]
mod tests;
