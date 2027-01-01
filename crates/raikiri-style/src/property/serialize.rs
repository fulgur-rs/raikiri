use cssparser::{CowRcStr, ParseError, Parser, ParserInput, ToCss as _, Token};

use super::calc_serialize::{
    CalcNode, CalcUnitKind, format_css_number, parse_calc_or_plain, serialize_calc_node,
    serialize_calc_node_as_angle, serialize_calc_number,
};
use super::parse::{channel_to_u8, parse_color, parse_color_float};
use super::types::*;

fn serialize_text_decoration_line(value: TextDecorationLine) -> Option<String> {
    if value.spelling_error || value.grammar_error {
        if value.spelling_error == value.grammar_error
            || value.underline
            || value.overline
            || value.line_through
            || value.blink
        {
            return None;
        }
        return Some(
            if value.spelling_error {
                "spelling-error"
            } else {
                "grammar-error"
            }
            .to_owned(),
        );
    }

    let mut components = Vec::with_capacity(4);
    for (enabled, component) in [
        (value.underline, "underline"),
        (value.overline, "overline"),
        (value.line_through, "line-through"),
        (value.blink, "blink"),
    ] {
        if enabled {
            components.push(component);
        }
    }
    Some(if components.is_empty() {
        "none".to_owned()
    } else {
        components.join(" ")
    })
}

/// Serializes a parsed [`PropertyValue`] back to canonical CSS text, for
/// WPT `test_valid_value` assertions that expect a specific serialization
/// rather than an echo of the input. Returns `None` for any variant this
/// crate cannot yet serialize (or, for `Width`/`Height`/`Min*`/`Max*`,
/// cannot *correctly* serialize with their current parsed representation —
/// see the Tier2 Phase 1 plan's Global Constraints). Callers should fall
/// back to echoing the raw input string when this returns `None`.
#[doc(hidden)]
pub fn serialize_value(value: &PropertyValue) -> Option<String> {
    match value {
        PropertyValue::ContainerType(kind) => Some(kind.as_css_str().to_owned()),
        PropertyValue::ContextualColor(color) => serialize_one_color(color.source.as_ref()),
        PropertyValue::All(keyword) => Some(keyword.as_css_str().to_owned()),
        PropertyValue::ColumnRuleBreak(value) | PropertyValue::RowRuleBreak(value) => {
            Some(value.as_css_str().to_owned())
        }
        PropertyValue::ColumnRuleVisibilityItems(value)
        | PropertyValue::RowRuleVisibilityItems(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::RuleOverlap(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::GapRuleInset(_, inset) => serialize_gap_rule_inset(inset),
        PropertyValue::GapRuleShorthand(shorthand) => serialize_gap_rule_shorthand(shorthand),
        PropertyValue::Fill(text)
        | PropertyValue::Stroke(text)
        | PropertyValue::FillOpacity(text)
        | PropertyValue::StrokeOpacity(text)
        | PropertyValue::StrokeWidth(text)
        | PropertyValue::FillRule(text)
        | PropertyValue::ClipRule(text)
        | PropertyValue::StrokeLinecap(text)
        | PropertyValue::StrokeLinejoin(text)
        | PropertyValue::StrokeMiterlimit(text)
        | PropertyValue::StrokeDasharray(text)
        | PropertyValue::StrokeDashoffset(text)
        | PropertyValue::SvgX(text)
        | PropertyValue::SvgY(text)
        | PropertyValue::SvgCx(text)
        | PropertyValue::SvgCy(text)
        | PropertyValue::SvgR(text)
        | PropertyValue::SvgRx(text)
        | PropertyValue::SvgRy(text)
        | PropertyValue::SvgD(text) => Some(text.to_string()),
        PropertyValue::FontSizeKeyword(keyword) => Some(keyword.as_css_str().to_owned()),
        PropertyValue::FontSizeCalc(calc) => Some(serialize_length_percentage_or_calc(
            &LengthPercentageOrCalc::RelativeCalc(*calc),
        )),
        PropertyValue::ColumnSpan(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::TransformBox(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::CornerTopLeftShape(shape)
        | PropertyValue::CornerTopRightShape(shape)
        | PropertyValue::CornerBottomRightShape(shape)
        | PropertyValue::CornerBottomLeftShape(shape) => Some(shape.to_css_string()),
        PropertyValue::CornerShape(shapes) => Some(serialize_corner_shapes(shapes)),
        PropertyValue::TextBoxTrim(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::TextBoxEdge(value) => Some(value.to_css_string()),
        PropertyValue::TextBox(value) => Some(value.to_css_string()),
        PropertyValue::ColumnWrap(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::AspectRatio(value) => Some(serialize_aspect_ratio(*value)),
        PropertyValue::ContainIntrinsicWidth(size)
        | PropertyValue::ContainIntrinsicHeight(size) => {
            Some(serialize_contain_intrinsic_size(size))
        }
        PropertyValue::PaddingTop(l)
        | PropertyValue::PaddingRight(l)
        | PropertyValue::PaddingBottom(l)
        | PropertyValue::PaddingLeft(l) => Some(serialize_padding_value(l)),
        PropertyValue::FontSize(l)
        | PropertyValue::BorderTopWidth(l)
        | PropertyValue::BorderRightWidth(l)
        | PropertyValue::BorderBottomWidth(l)
        | PropertyValue::BorderLeftWidth(l)
        | PropertyValue::OutlineWidth(l)
        | PropertyValue::OutlineOffset(l) => Some(serialize_length(l)),
        PropertyValue::OverflowClipMargin(margin) => Some(serialize_overflow_clip_margin(margin)),

        PropertyValue::BorderImageSlice(slice) => {
            let sides = serialize_sides(&slice.offsets, |offset| match *offset {
                BorderImageSliceOffset::Number(value) => serialize_number(value),
                BorderImageSliceOffset::Percent(value) => serialize_percentage(value),
            });
            Some(if slice.fill {
                format!("{sides} fill")
            } else {
                sides
            })
        }
        PropertyValue::BorderImageWidth(sides) => Some(serialize_sides(sides, |side| match side {
            BorderImageWidthSide::LengthPercentage(length) => {
                serialize_length_percentage_or_calc(length)
            }
            BorderImageWidthSide::Number(value) => serialize_number(*value),
            BorderImageWidthSide::Auto => "auto".to_owned(),
        })),
        PropertyValue::BorderImageOutset(sides) => {
            Some(serialize_sides(sides, |side| match side {
                BorderImageOutsetSide::Length(length) => serialize_length(length),
                BorderImageOutsetSide::Number(value) => serialize_number(*value),
            }))
        }
        PropertyValue::BorderImageRepeat(repeat) => Some(if repeat.horizontal == repeat.vertical {
            repeat.horizontal.as_css_str().to_owned()
        } else {
            format!(
                "{} {}",
                repeat.horizontal.as_css_str(),
                repeat.vertical.as_css_str()
            )
        }),

        PropertyValue::BorderRadiusTopLeft(corner)
        | PropertyValue::BorderRadiusTopRight(corner)
        | PropertyValue::BorderRadiusBottomRight(corner)
        | PropertyValue::BorderRadiusBottomLeft(corner) => {
            let horizontal = serialize_length_percentage_or_calc(&corner.horizontal);
            Some(if corner.horizontal == corner.vertical {
                horizontal
            } else {
                format!(
                    "{horizontal} {}",
                    serialize_length_percentage_or_calc(&corner.vertical)
                )
            })
        }

        PropertyValue::BorderTopWidthCssWide(kw)
        | PropertyValue::BorderRightWidthCssWide(kw)
        | PropertyValue::BorderBottomWidthCssWide(kw)
        | PropertyValue::BorderLeftWidthCssWide(kw)
        | PropertyValue::BorderTopStyleCssWide(kw)
        | PropertyValue::BorderRightStyleCssWide(kw)
        | PropertyValue::BorderBottomStyleCssWide(kw)
        | PropertyValue::BorderLeftStyleCssWide(kw)
        | PropertyValue::BorderTopColorCssWide(kw)
        | PropertyValue::BorderRightColorCssWide(kw)
        | PropertyValue::BorderBottomColorCssWide(kw)
        | PropertyValue::BorderLeftColorCssWide(kw)
        | PropertyValue::BorderCssWide(kw)
        | PropertyValue::BorderTopCssWide(kw)
        | PropertyValue::BorderRightCssWide(kw)
        | PropertyValue::BorderBottomCssWide(kw)
        | PropertyValue::BorderLeftCssWide(kw) => Some(kw.as_css_str().to_owned()),

        PropertyValue::Top(v)
        | PropertyValue::Right(v)
        | PropertyValue::Bottom(v)
        | PropertyValue::Left(v)
        | PropertyValue::MarginTop(v)
        | PropertyValue::MarginRight(v)
        | PropertyValue::MarginBottom(v)
        | PropertyValue::MarginLeft(v) => Some(serialize_length_or_auto(v)),

        PropertyValue::Padding(sides) => Some(serialize_sides(sides, serialize_padding_value)),
        PropertyValue::BorderWidth(sides) => Some(serialize_sides(sides, serialize_length)),
        PropertyValue::Margin(sides) => Some(serialize_sides(sides, serialize_length_or_auto)),
        PropertyValue::Inset(sides) => Some(serialize_sides(sides, serialize_length_or_auto)),

        PropertyValue::PaddingInline(pair) | PropertyValue::PaddingBlock(pair) => {
            Some(serialize_start_end(pair, serialize_padding_value))
        }
        PropertyValue::MarginInline(pair)
        | PropertyValue::MarginBlock(pair)
        | PropertyValue::InsetInline(pair)
        | PropertyValue::InsetBlock(pair) => {
            Some(serialize_start_end(pair, serialize_length_or_auto))
        }

        // Width/Height/MinWidth/MinHeight/MaxWidth/MaxHeight all wrap
        // LengthOrAuto too. `LengthOrAuto::Auto` stands for `auto` on the
        // preferred and minimum sizes but for `none` on the maximum sizes,
        // so serializing it here would silently turn a correctly echoed
        // "none" into a wrong "auto"; only the unambiguous plain length is
        // serialized and the rest falls back to the echo.
        // A plain length carries no such ambiguity (`0` reads back `0px`).
        PropertyValue::Width(LengthOrAuto::Length(length))
        | PropertyValue::Height(LengthOrAuto::Length(length))
        | PropertyValue::MinWidth(LengthOrAuto::Length(length))
        | PropertyValue::MinHeight(LengthOrAuto::Length(length))
        | PropertyValue::MaxWidth(LengthOrAuto::Length(length))
        | PropertyValue::MaxHeight(LengthOrAuto::Length(length))
        | PropertyValue::InlineSize(LengthOrAuto::Length(length))
        | PropertyValue::BlockSize(LengthOrAuto::Length(length)) => Some(serialize_length(length)),
        PropertyValue::FlexGrow(value) | PropertyValue::FlexShrink(value) => {
            Some(serialize_number(*value))
        }
        PropertyValue::FontFamily(families) => Some(serialize_font_family_list(families)),
        PropertyValue::Width(_)
        | PropertyValue::Height(_)
        | PropertyValue::MinWidth(_)
        | PropertyValue::MinHeight(_)
        | PropertyValue::MaxWidth(_)
        | PropertyValue::MaxHeight(_)
        | PropertyValue::InlineSize(_)
        | PropertyValue::BlockSize(_) => None,

        // `color`/`background-color`/`border-*-color`/`text-decoration-color`/
        // `outline-color` (including the `border-color` shorthand here) are
        // deliberately absent even though they carry `CssColor`/
        // `CurrentColor`-wrapping payloads: see `serialize_color_value`,
        // which serializes them from raw CSS text instead, because the
        // parsed value alone cannot distinguish keyword syntax from
        // legacy-functional syntax from modern-functional syntax (all three
        // can produce the same `CssColor`).
        PropertyValue::BorderColor(_) => None,

        PropertyValue::TextDecorationStyle(value) => Some(value.as_css_str().to_owned()),

        PropertyValue::TextDecorationLine(value) => serialize_text_decoration_line(*value),

        PropertyValue::TextDecorationSkipInk(value) => Some(value.as_css_str().to_owned()),

        PropertyValue::TextDecorationSkipSpaces(value) => Some(
            match value {
                TextDecorationSkipSpaces::None => "none",
                TextDecorationSkipSpaces::All => "all",
                TextDecorationSkipSpaces::Start => "start",
                TextDecorationSkipSpaces::End => "end",
                TextDecorationSkipSpaces::StartEnd => "start end",
            }
            .to_owned(),
        ),

        PropertyValue::TextDecorationInset(inset) => Some(match inset {
            TextDecorationInset::Auto => "auto".to_owned(),
            TextDecorationInset::Lengths { start, end } => {
                let start = serialize_length(start);
                let end = serialize_length(end);
                if start == end {
                    start
                } else {
                    format!("{start} {end}")
                }
            }
        }),

        PropertyValue::TextUnderlineOffset(value) => Some(serialize_text_underline_offset(value)),

        PropertyValue::TextUnderlinePosition(value) => {
            if (value.from_font && value.under) || (value.left && value.right) {
                None
            } else if *value == TextUnderlinePosition::AUTO {
                Some("auto".to_owned())
            } else {
                let mut parts = Vec::with_capacity(3);
                if value.from_font {
                    parts.push("from-font");
                }
                if value.under {
                    parts.push("under");
                }
                if value.left {
                    parts.push("left");
                }
                if value.right {
                    parts.push("right");
                }
                Some(parts.join(" "))
            }
        }

        PropertyValue::TextEmphasisPosition(value) => Some(match value {
            TextEmphasisPosition::Auto => "auto".to_owned(),
            TextEmphasisPosition::Position {
                vertical,
                horizontal,
            } => {
                let vertical = match vertical {
                    TextEmphasisVEdge::Over => "over",
                    TextEmphasisVEdge::Under => "under",
                };
                match horizontal {
                    Some(TextEmphasisHEdge::Left) => format!("{vertical} left"),
                    Some(TextEmphasisHEdge::Right) | None => vertical.to_owned(),
                }
            }
        }),

        PropertyValue::TextEmphasisStyle(value) => Some(match value {
            TextEmphasisStyle::None => "none".to_owned(),
            TextEmphasisStyle::String(value) => {
                Token::QuotedString(CowRcStr::from(value.as_str())).to_css_string()
            }
            TextEmphasisStyle::Shape { fill, shape } => {
                let shape = match shape {
                    TextEmphasisShape::Dot => "dot",
                    TextEmphasisShape::Circle => "circle",
                    TextEmphasisShape::DoubleCircle => "double-circle",
                    TextEmphasisShape::Triangle => "triangle",
                    TextEmphasisShape::Sesame => "sesame",
                };
                match fill {
                    TextEmphasisFill::Filled => shape.to_owned(),
                    TextEmphasisFill::Open => format!("open {shape}"),
                }
            }
            // A fill-only specified value keeps its fill-only form: its shape
            // is resolved against writing mode only at computed-value time,
            // so reading it back as a shape would pin it to `circle` (CSS
            // Text Decoration 3 §3.1).
            TextEmphasisStyle::DefaultShape { fill } => match fill {
                TextEmphasisFill::Filled => "filled".to_owned(),
                TextEmphasisFill::Open => "open".to_owned(),
            },
        }),

        PropertyValue::HangingPunctuation(value) => Some(value.as_css_str().to_owned()),

        PropertyValue::TextAutospace(value) => Some(match value {
            TextAutospace::Normal => "normal".to_owned(),
            TextAutospace::Auto => "auto".to_owned(),
            TextAutospace::NoAutospace => "no-autospace".to_owned(),
            TextAutospace::Custom {
                ideograph_alpha,
                ideograph_numeric,
                punctuation,
                mode,
            } => {
                let mut parts = Vec::new();
                if *ideograph_alpha {
                    parts.push("ideograph-alpha");
                }
                if *ideograph_numeric {
                    parts.push("ideograph-numeric");
                }
                if *punctuation {
                    parts.push("punctuation");
                }
                match mode {
                    TextAutospaceMode::None => {}
                    TextAutospaceMode::Insert => parts.push("insert"),
                    TextAutospaceMode::Replace => parts.push("replace"),
                }
                parts.join(" ")
            }
        }),

        PropertyValue::WordSpaceTransform(value) => Some(value.as_css_str().to_owned()),

        PropertyValue::TextSpacingTrim(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::InitialLetter(value) => Some(value.to_css_string()),

        PropertyValue::FontKerning(value) => Some(value.as_css_str().to_owned()),

        PropertyValue::FontOpticalSizing(value) => Some(value.as_css_str().to_owned()),

        PropertyValue::FontVariantEmoji(value) => Some(value.as_css_str().to_owned()),

        PropertyValue::FontLanguageOverride(value) => Some(match value {
            FontLanguageOverride::Normal => "normal".to_owned(),
            FontLanguageOverride::String(value) => {
                Token::QuotedString(CowRcStr::from(value.as_str())).to_css_string()
            }
        }),

        PropertyValue::FontVariantLigatures(value) => Some(value.as_css_str().to_owned()),

        PropertyValue::FontSynthesis(value) => {
            let mut keywords = Vec::with_capacity(4);
            if value.weight {
                keywords.push("weight");
            }
            match value.style {
                FontSynthesisStyle::None => {}
                FontSynthesisStyle::Auto => keywords.push("style"),
                FontSynthesisStyle::ObliqueOnly => keywords.push("oblique-only"),
            }
            if value.small_caps {
                keywords.push("small-caps");
            }
            if value.position {
                keywords.push("position");
            }
            Some(if keywords.is_empty() {
                "none".to_owned()
            } else {
                keywords.join(" ")
            })
        }

        PropertyValue::FontVariantPosition(value) => Some(value.as_css_str().to_owned()),

        PropertyValue::FontPalette(value) => Some(match value {
            FontPaletteValue::Normal => "normal".to_owned(),
            FontPaletteValue::Light => "light".to_owned(),
            FontPaletteValue::Dark => "dark".to_owned(),
            FontPaletteValue::Palette(identifier) => {
                Token::Ident(CowRcStr::from(identifier.as_str())).to_css_string()
            }
        }),

        PropertyValue::FontVariantNumeric(value) => {
            let mut keywords = Vec::with_capacity(8);
            if value.lining_nums {
                keywords.push("lining-nums");
            }
            if value.oldstyle_nums {
                keywords.push("oldstyle-nums");
            }
            if value.proportional_nums {
                keywords.push("proportional-nums");
            }
            if value.tabular_nums {
                keywords.push("tabular-nums");
            }
            if value.diagonal_fractions {
                keywords.push("diagonal-fractions");
            }
            if value.stacked_fractions {
                keywords.push("stacked-fractions");
            }
            if value.ordinal {
                keywords.push("ordinal");
            }
            if value.slashed_zero {
                keywords.push("slashed-zero");
            }
            Some(if keywords.is_empty() {
                "normal".to_owned()
            } else {
                keywords.join(" ")
            })
        }

        PropertyValue::FontVariantEastAsian(value) => {
            let mut keywords = Vec::with_capacity(3);
            match value.variant {
                Some(FontVariantEastAsianVariant::Jis78) => keywords.push("jis78"),
                Some(FontVariantEastAsianVariant::Jis83) => keywords.push("jis83"),
                Some(FontVariantEastAsianVariant::Jis90) => keywords.push("jis90"),
                Some(FontVariantEastAsianVariant::Jis04) => keywords.push("jis04"),
                Some(FontVariantEastAsianVariant::Simplified) => keywords.push("simplified"),
                Some(FontVariantEastAsianVariant::Traditional) => keywords.push("traditional"),
                None => {}
            }
            match value.width {
                Some(FontVariantEastAsianWidth::FullWidth) => keywords.push("full-width"),
                Some(FontVariantEastAsianWidth::ProportionalWidth) => {
                    keywords.push("proportional-width")
                }
                None => {}
            }
            if value.ruby {
                keywords.push("ruby");
            }
            Some(if keywords.is_empty() {
                "normal".to_owned()
            } else {
                keywords.join(" ")
            })
        }

        PropertyValue::FontVariationSettings(value) => Some(match value {
            FontVariationSettings::Normal => "normal".to_owned(),
            FontVariationSettings::Settings(settings) if settings.is_empty() => "normal".to_owned(),
            FontVariationSettings::Settings(settings) => settings
                .iter()
                .map(|setting| {
                    let tag =
                        Token::QuotedString(CowRcStr::from(setting.tag.as_str())).to_css_string();
                    format!("{tag} {}", serialize_number(setting.value))
                })
                .collect::<Vec<_>>()
                .join(", "),
        }),

        PropertyValue::FontFeatureSettings(value) => Some(match value {
            FontFeatureSettings::Normal => "normal".to_owned(),
            FontFeatureSettings::Features(settings) if settings.is_empty() => "normal".to_owned(),
            FontFeatureSettings::Features(settings) => settings
                .iter()
                .map(|setting| {
                    let tag = std::str::from_utf8(&setting.tag).ok()?;
                    let tag = Token::QuotedString(CowRcStr::from(tag)).to_css_string();
                    Some(format!("{tag} {}", setting.value))
                })
                .collect::<Option<Vec<_>>>()?
                .join(", "),
        }),

        // Single-keyword properties whose parser accepts exactly the keywords
        // in their keyword table (ASCII case-insensitively) with no legacy
        // remap, so the specified keyword serializes as its canonical
        // lowercase spelling (`CENTER` becomes `center` instead of echoing
        // the raw input):
        // - `text-align` keeps `match-parent`/`justify-all`/`-internal-center`/
        //   `inherit` as specified here; resolving them against the parent
        //   belongs to the cascade, and the computed layer filters the
        //   intermediate-only ones out.
        // - `text-transform` accepts components in any order and normalizes to
        //   the table order (`FULL-WIDTH CAPITALIZE` becomes
        //   `capitalize full-width`).
        // - `word-break: break-word` keeps its keyword here; its
        //   cross-property effect on `overflow-wrap` belongs to the cascade.
        // - `text-justify: distribute` keeps its legacy keyword here; the
        //   computed layer remaps it to `inter-character`.
        // - `white-space` accepts only single classic keywords (this parser
        //   does no shorthand expansion), and `writing-mode` accepts only the
        //   five modern keywords (no SVG legacy values), so neither needs a
        //   remap here. The `writing-mode` renderer fallback lives in the
        //   computed-value layer, outside this function.
        PropertyValue::TextAlign(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::Direction(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::TextTransform(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::WordBreak(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::OverflowWrap(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::WhiteSpace(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::WhiteSpaceCollapse(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::TextWrap(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::TextWrapStyle(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::Hyphens(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::LineBreak(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::TextJustify(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::TextGroupAlign(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::TextAlignLast(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::TextCombineUpright(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::TextOrientation(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::UnicodeBidi(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::FontVariantCaps(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::WritingMode(value) => Some(value.as_css_str().to_owned()),
        PropertyValue::BackgroundRepeat(list) => {
            Some(serialize_layer_list(list, serialize_background_repeat))
        }
        PropertyValue::BackgroundAttachment(list) => Some(serialize_layer_list(list, |value| {
            value.as_css_str().to_owned()
        })),
        PropertyValue::BackgroundClip(list) | PropertyValue::BackgroundOrigin(list) => {
            Some(serialize_layer_list(list, |value| {
                value.as_css_str().to_owned()
            }))
        }
        PropertyValue::BackgroundSize(list) => {
            Some(serialize_layer_list(list, serialize_background_size))
        }
        PropertyValue::BackgroundBlendMode(list) => Some(serialize_layer_list(list, |value| {
            value.as_css_str().to_owned()
        })),
        PropertyValue::MaskSize(list) => {
            Some(serialize_layer_list(list, serialize_background_size))
        }
        PropertyValue::MaskRepeat(list) => {
            Some(serialize_layer_list(list, serialize_background_repeat))
        }
        PropertyValue::MaskOrigin(list) | PropertyValue::MaskClip(list) => {
            Some(serialize_layer_list(list, |value| {
                value.as_css_str().to_owned()
            }))
        }
        PropertyValue::MaskComposite(list) => Some(serialize_layer_list(list, |value| {
            value.as_css_str().to_owned()
        })),
        PropertyValue::MaskMode(list) => Some(serialize_layer_list(list, |value| {
            value.as_css_str().to_owned()
        })),

        // Not canonically serialized yet: callers fall back to echoing the
        // raw input. A new variant must be added either to an arm above or
        // here, so the choice is explicit rather than a silent wildcard.
        PropertyValue::CustomProperty(..)
        | PropertyValue::Deferred(..)
        | PropertyValue::Color(..)
        | PropertyValue::ModernColor(..)
        | PropertyValue::BackgroundColor(..)
        | PropertyValue::FontSizeRelative(..)
        | PropertyValue::FontWeight(..)
        | PropertyValue::LineHeight(..)
        | PropertyValue::Display(..)
        | PropertyValue::ListStyleType(..)
        | PropertyValue::ListStylePosition(..)
        | PropertyValue::ListStyle(..)
        | PropertyValue::ListStyleImage(..)
        | PropertyValue::CounterReset(..)
        | PropertyValue::CounterIncrement(..)
        | PropertyValue::CounterSet(..)
        | PropertyValue::Content(..)
        | PropertyValue::StringSet(..)
        | PropertyValue::Position(..)
        | PropertyValue::TextIndent(..)
        | PropertyValue::MarginTopInherit
        | PropertyValue::MarginRightInherit
        | PropertyValue::MarginBottomInherit
        | PropertyValue::MarginLeftInherit
        | PropertyValue::MarginInherit
        | PropertyValue::BorderTopStyle(..)
        | PropertyValue::BorderRightStyle(..)
        | PropertyValue::BorderBottomStyle(..)
        | PropertyValue::BorderLeftStyle(..)
        | PropertyValue::BorderTopColor(..)
        | PropertyValue::BorderRightColor(..)
        | PropertyValue::BorderBottomColor(..)
        | PropertyValue::BorderLeftColor(..)
        | PropertyValue::ContextualShorthand(..)
        | PropertyValue::Border(..)
        | PropertyValue::BorderTop(..)
        | PropertyValue::BorderRight(..)
        | PropertyValue::BorderBottom(..)
        | PropertyValue::BorderLeft(..)
        | PropertyValue::BorderStyle(..)
        | PropertyValue::BorderBlock(..)
        | PropertyValue::BorderInline(..)
        | PropertyValue::BorderBlockWidth(..)
        | PropertyValue::BorderBlockStyle(..)
        | PropertyValue::BorderBlockColor(..)
        | PropertyValue::BorderInlineWidth(..)
        | PropertyValue::BorderInlineStyle(..)
        | PropertyValue::BorderInlineColor(..)
        | PropertyValue::BoxSizing(..)
        | PropertyValue::OverflowX(..)
        | PropertyValue::OverflowY(..)
        | PropertyValue::Overflow(..)
        | PropertyValue::TextDecorationColor(..)
        | PropertyValue::TextDecoration(..)
        | PropertyValue::VerticalAlign(..)
        | PropertyValue::FontStyle(..)
        | PropertyValue::Visibility(..)
        | PropertyValue::ZIndex(..)
        | PropertyValue::LetterSpacing(..)
        | PropertyValue::WordSpacing(..)
        | PropertyValue::BreakBefore(..)
        | PropertyValue::BreakAfter(..)
        | PropertyValue::BreakInside(..)
        | PropertyValue::Float(..)
        | PropertyValue::Clear(..)
        | PropertyValue::TextWrapShorthand(..)
        | PropertyValue::FlexDirection(..)
        | PropertyValue::FlexWrap(..)
        | PropertyValue::FlexBasis(..)
        | PropertyValue::Flex(..)
        | PropertyValue::FlexFlow(..)
        | PropertyValue::Order(..)
        | PropertyValue::JustifyContent(..)
        | PropertyValue::AlignContent(..)
        | PropertyValue::AlignItems(..)
        | PropertyValue::AlignSelf(..)
        | PropertyValue::RowGap(..)
        | PropertyValue::ColumnGap(..)
        | PropertyValue::Gap(..)
        | PropertyValue::ContainIntrinsicSize(..)
        | PropertyValue::PlaceContent(..)
        | PropertyValue::TabSize(..)
        | PropertyValue::TextAlignAll(..)
        | PropertyValue::Quotes(..)
        | PropertyValue::QuotesAuto
        | PropertyValue::TextShadow(..)
        | PropertyValue::BorderRadius(..)
        | PropertyValue::BorderRadiusInherit
        | PropertyValue::BoxShadow(..)
        | PropertyValue::Outline(..)
        | PropertyValue::OutlineStyle(..)
        | PropertyValue::OutlineColor(..)
        | PropertyValue::GridArea(..)
        | PropertyValue::Grid(..)
        | PropertyValue::GridTemplate(..)
        | PropertyValue::GridTemplateColumns(..)
        | PropertyValue::GridTemplateRows(..)
        | PropertyValue::GridTemplateAreas(..)
        | PropertyValue::GridAutoColumns(..)
        | PropertyValue::GridAutoRows(..)
        | PropertyValue::GridAutoFlow(..)
        | PropertyValue::GridRowStart(..)
        | PropertyValue::GridRowEnd(..)
        | PropertyValue::GridColumnStart(..)
        | PropertyValue::GridColumnEnd(..)
        | PropertyValue::GridRow(..)
        | PropertyValue::GridColumn(..)
        | PropertyValue::JustifyItems(..)
        | PropertyValue::JustifySelf(..)
        | PropertyValue::PlaceItems(..)
        | PropertyValue::PlaceSelf(..)
        | PropertyValue::Orphans(..)
        | PropertyValue::Widows(..)
        | PropertyValue::RubyPosition(..)
        | PropertyValue::BackgroundPosition(..)
        | PropertyValue::BackgroundPositionX(..)
        | PropertyValue::BackgroundPositionY(..)
        | PropertyValue::BackgroundImage(..)
        | PropertyValue::Background(..)
        | PropertyValue::BorderImageSource(..)
        | PropertyValue::BorderImage(..)
        | PropertyValue::ObjectFit(..)
        | PropertyValue::ImageRendering(..)
        | PropertyValue::ObjectPosition(..)
        | PropertyValue::TransformOrigin(..)
        | PropertyValue::Opacity(..)
        | PropertyValue::Isolation(..)
        | PropertyValue::BoxDecorationBreak(..)
        | PropertyValue::MixBlendMode(..)
        | PropertyValue::Contain(..)
        | PropertyValue::WillChange(..)
        | PropertyValue::MaskImage(..)
        | PropertyValue::MaskPosition(..)
        | PropertyValue::Mask(..)
        | PropertyValue::ClipPath(..)
        | PropertyValue::BorderShape(..)
        | PropertyValue::ShapeOutside(..)
        | PropertyValue::ShapeMargin(..)
        | PropertyValue::ShapeImageThreshold(..)
        | PropertyValue::Transform(..)
        | PropertyValue::Translate(..)
        | PropertyValue::Rotate(..)
        | PropertyValue::Scale(..)
        | PropertyValue::OffsetPath(..)
        | PropertyValue::OffsetDistance(..)
        | PropertyValue::OffsetPosition(..)
        | PropertyValue::OffsetAnchor(..)
        | PropertyValue::OffsetRotate(..)
        | PropertyValue::Filter(..)
        | PropertyValue::BackdropFilter(..)
        | PropertyValue::TableLayout(..)
        | PropertyValue::TextOverflow(..)
        | PropertyValue::LineClamp(..)
        | PropertyValue::WebkitBoxOrient(..)
        | PropertyValue::RowRuleWidth(..)
        | PropertyValue::RowRuleStyle(..)
        | PropertyValue::RowRuleColor(..)
        | PropertyValue::GapRuleList(..)
        | PropertyValue::BorderCollapse(..)
        | PropertyValue::BorderSpacing(..)
        | PropertyValue::CaptionSide(..)
        | PropertyValue::EmptyCells(..)
        | PropertyValue::Font(..)
        | PropertyValue::TextDecorationThickness(..)
        | PropertyValue::Page(..)
        | PropertyValue::ColumnCount(..)
        | PropertyValue::ColumnWidth(..)
        | PropertyValue::Columns(..)
        | PropertyValue::ColumnFill(..)
        | PropertyValue::ColumnHeight(..)
        | PropertyValue::ColumnRule(..)
        | PropertyValue::ColumnRuleWidth(..)
        | PropertyValue::ColumnRuleStyle(..)
        | PropertyValue::ColumnRuleColor(..)
        | PropertyValue::MinBlockSize(..)
        | PropertyValue::MinInlineSize(..)
        | PropertyValue::MaxInlineSize(..)
        | PropertyValue::MaxBlockSize(..)
        | PropertyValue::HyphenateCharacter(..)
        | PropertyValue::HyphenateLimitChars(..)
        | PropertyValue::TextSpacingShorthand(..)
        | PropertyValue::TextEmphasisColor(..)
        | PropertyValue::TextEmphasis(..) => None,
    }
}

/// Serializes a `contain-intrinsic-width` or `-height` value: the optional `auto`, then the
/// length or `none`.
fn serialize_contain_intrinsic_size(size: &ContainIntrinsicSize) -> String {
    let length = size.length.as_ref().map_or_else(
        || "none".to_owned(),
        |length| match length {
            ContainIntrinsicLength::Length(length) => serialize_length(length),
            ContainIntrinsicLength::Calc(calc) => serialize_relative_calc_length_percentage(calc),
        },
    );
    if size.auto {
        format!("auto {length}")
    } else {
        length
    }
}

/// Serializes one item per background layer, separated by `", "`.
fn serialize_layer_list<T>(list: &[T], item: impl Fn(&T) -> String) -> String {
    list.iter().map(item).collect::<Vec<_>>().join(", ")
}

/// Serializes one `<repeat-style>` in its shortest form (CSSOM shortest
/// serialization): `repeat-x` / `repeat-y` for their two-keyword
/// equivalents, and one keyword when both axes match.
fn serialize_background_repeat(value: &BackgroundRepeat) -> String {
    use BackgroundRepeatKeyword::{NoRepeat, Repeat};
    match (value.x, value.y) {
        (x, y) if x == y => x.as_css_str().to_owned(),
        (Repeat, NoRepeat) => "repeat-x".to_owned(),
        (NoRepeat, Repeat) => "repeat-y".to_owned(),
        (x, y) => format!("{} {}", x.as_css_str(), y.as_css_str()),
    }
}

/// Serializes one `<bg-size>`: `auto auto` as `auto`, and an explicit
/// width with both axes, since an omitted height means `auto`
/// (`1px` reads back as `1px auto`).
fn serialize_background_size(value: &BackgroundSize) -> String {
    match value {
        BackgroundSize::Cover => "cover".to_owned(),
        BackgroundSize::Contain => "contain".to_owned(),
        BackgroundSize::Explicit {
            width: LengthOrAuto::Auto,
            height: LengthOrAuto::Auto,
        } => "auto".to_owned(),
        BackgroundSize::Explicit { width, height } => format!(
            "{} {}",
            serialize_length_or_auto(width),
            serialize_length_or_auto(height)
        ),
    }
}

/// Serializes a `font-family` list (CSSOM §"Serializing CSS values"): a
/// generic family as its lowercase keyword, and a family name as a sequence
/// of identifiers when that reads back as the same name, otherwise as a
/// string.
fn serialize_font_family_list(families: &[FontFamilyName]) -> String {
    families
        .iter()
        .map(|family| match family.1 {
            FontFamilyKind::Generic => family.as_str().to_ascii_lowercase(),
            FontFamilyKind::Named => serialize_family_name(family.as_str()),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn serialize_family_name(name: &str) -> String {
    let words: Vec<&str> = name.split(' ').collect();
    let plain = words.iter().all(|word| {
        let mut identifier = String::new();
        cssparser::serialize_identifier(word, &mut identifier)
            .expect("serializing into a String cannot fail");
        !word.is_empty() && identifier == *word && !is_reserved_family_word(word)
    });
    if plain {
        return name.to_owned();
    }
    let mut quoted = String::new();
    cssparser::serialize_string(name, &mut quoted).expect("serializing into a String cannot fail");
    quoted
}

/// Words that would read back as a keyword rather than a family name when
/// written unquoted.
fn is_reserved_family_word(word: &str) -> bool {
    [
        "inherit",
        "initial",
        "unset",
        "revert",
        "revert-layer",
        "default",
        "serif",
        "sans-serif",
        "cursive",
        "fantasy",
        "monospace",
        "system-ui",
        "emoji",
        "math",
        "fangsong",
        "ui-serif",
        "ui-sans-serif",
        "ui-monospace",
        "ui-rounded",
        "caption",
        "icon",
        "menu",
        "message-box",
        "small-caption",
        "status-bar",
    ]
    .iter()
    .any(|reserved| word.eq_ignore_ascii_case(reserved))
}

/// Serializes a numeric CSS dimension (`10px`, `1.5em`). `unit` is always a
/// CSS unit name, so it needs no identifier escaping.
pub(crate) fn serialize_dimension(value: f32, unit: &str) -> String {
    format!("{}{unit}", format_css_number(value))
}

/// Serializes a percentage from its own number (`12.5` is `12.5%`).
pub(crate) fn serialize_percentage(value: f32) -> String {
    format!("{}%", format_css_number(value))
}

/// Serializes a [`Length`] back to CSS text (`Length::Px(10.0)` -> `"10px"`).
pub(crate) fn serialize_length(length: &Length) -> String {
    match *length {
        Length::Px(v) => serialize_dimension(v, "px"),
        Length::Em(v) => serialize_dimension(v, "em"),
        Length::Rem(v) => serialize_dimension(v, "rem"),
        Length::Percent(v) => serialize_percentage(v),
        Length::Pt(v) => serialize_dimension(v, "pt"),
        Length::Ex(v) => serialize_dimension(v, "ex"),
        Length::Rex(v) => serialize_dimension(v, "rex"),
        Length::Ch(v) => serialize_dimension(v, "ch"),
        Length::Rch(v) => serialize_dimension(v, "rch"),
        Length::Ic(v) => serialize_dimension(v, "ic"),
        Length::Ric(v) => serialize_dimension(v, "ric"),
        Length::Cm(v) => serialize_dimension(v, "cm"),
        Length::Mm(v) => serialize_dimension(v, "mm"),
        Length::Q(v) => serialize_dimension(v, "q"),
        Length::In(v) => serialize_dimension(v, "in"),
        Length::Pc(v) => serialize_dimension(v, "pc"),
        Length::Lh(v) => serialize_dimension(v, "lh"),
        Length::Rlh(v) => serialize_dimension(v, "rlh"),
        Length::Vw(v) => serialize_dimension(v, "vw"),
        Length::Vh(v) => serialize_dimension(v, "vh"),
        Length::Vi(v) => serialize_dimension(v, "vi"),
        Length::Vb(v) => serialize_dimension(v, "vb"),
        Length::Vmin(v) => serialize_dimension(v, "vmin"),
        Length::Vmax(v) => serialize_dimension(v, "vmax"),
        Length::SizedViewport(size, unit, v) => {
            serialize_dimension(v, &format!("{}{}", size.prefix(), unit.name()))
        }
    }
}

/// `LengthOrAuto::Calc` is never constructed by any parser in this file
/// today (verified: no `LengthOrAuto::Calc(` or `::Calc(` construction site
/// exists in `property.rs`). This keeps the match exhaustive and gives a
/// spec-plausible `calc()` serialization if that ever changes, rather than
/// a `match` arm that would need revisiting the moment it does.
pub(crate) fn serialize_calc_length_percentage(calc: &CalcLengthPercentage) -> String {
    if calc.px == 0.0 {
        return format!("calc({})", serialize_percentage(calc.percent));
    }
    if calc.percent == 0.0 {
        return format!("calc({})", serialize_dimension(calc.px, "px"));
    }
    if calc.px >= 0.0 {
        format!(
            "calc({} + {})",
            serialize_percentage(calc.percent),
            serialize_dimension(calc.px, "px")
        )
    } else {
        format!(
            "calc({} - {})",
            serialize_percentage(calc.percent),
            serialize_dimension(-calc.px, "px")
        )
    }
}

/// Serializes a [`RelativeCalcLengthPercentage`] as a `calc()` sum, one term
/// per non-zero coefficient in the canonical order of CSS Values 4 "Serialization"
/// (<https://www.w3.org/TR/css-values-4/#calc-serialize>): the percentage
/// first, then dimensions sorted by unit name.
pub(crate) fn serialize_relative_calc_length_percentage(
    calc: &RelativeCalcLengthPercentage,
) -> String {
    let unit_name = |unit| match unit {
        RelativeCalcUnit::Em => "em",
        RelativeCalcUnit::Ch => "ch",
        RelativeCalcUnit::Rem => "rem",
        RelativeCalcUnit::Lh => "lh",
        RelativeCalcUnit::Rlh => "rlh",
        RelativeCalcUnit::Vw => "vw",
        RelativeCalcUnit::Vh => "vh",
        RelativeCalcUnit::Vi => "vi",
        RelativeCalcUnit::Vb => "vb",
        RelativeCalcUnit::Vmin => "vmin",
        RelativeCalcUnit::Vmax => "vmax",
    };
    let mut terms = vec![(calc.px, "px")];
    terms.extend(
        calc.relative_terms()
            .map(|(unit, coefficient)| (coefficient, unit_name(unit))),
    );
    terms.sort_by_key(|(_, unit)| *unit);
    terms.insert(0, (calc.percent, "%"));
    let mut expression = String::new();
    for (coefficient, unit) in terms {
        if coefficient == 0.0 {
            continue;
        }
        if expression.is_empty() {
            if coefficient.is_sign_negative() {
                expression.push('-');
            }
        } else if coefficient.is_sign_negative() {
            expression.push_str(" - ");
        } else {
            expression.push_str(" + ");
        }
        if unit == "%" {
            expression.push_str(&serialize_percentage(coefficient.abs()));
        } else {
            expression.push_str(&serialize_dimension(coefficient.abs(), unit));
        }
    }
    if expression.is_empty() {
        expression.push_str("0px");
    }
    format!("calc({expression})")
}

/// Serializes a [`LengthOrAuto`] back to CSS text. Callers must confirm
/// `Auto` is unambiguous for the property they are serializing before
/// using this — see the `Width`/`Height`/`Min*`/`Max*` exclusion in
/// [`serialize_value`].
pub(crate) fn serialize_length_or_auto(value: &LengthOrAuto) -> String {
    match value {
        LengthOrAuto::Length(l) => serialize_length(l),
        LengthOrAuto::Auto => "auto".to_owned(),
        LengthOrAuto::Calc(calc) => serialize_calc_length_percentage(calc),
        LengthOrAuto::RelativeCalc(calc) => serialize_relative_calc_length_percentage(calc),
        LengthOrAuto::Math(value) => value.to_css(),
        LengthOrAuto::MinContent => "min-content".to_owned(),
        LengthOrAuto::MaxContent => "max-content".to_owned(),
        LengthOrAuto::FitContent => "fit-content".to_owned(),
        LengthOrAuto::Stretch => "stretch".to_owned(),
        LengthOrAuto::FitContentOf(limit) => {
            format!(
                "fit-content({})",
                serialize_length_percentage_or_calc(limit)
            )
        }
    }
}

/// Serializes a [`PaddingValue`] back to CSS text.
pub(crate) fn serialize_padding_value(value: &PaddingValue) -> String {
    match value {
        PaddingValue::Linear(value) => serialize_length_percentage_or_calc(value),
        PaddingValue::Math(value) => value.to_css(),
    }
}

/// Serializes a [`LengthPercentageOrCalc`] back to CSS text.
pub(crate) fn serialize_length_percentage_or_calc(value: &LengthPercentageOrCalc) -> String {
    match value {
        LengthPercentageOrCalc::Length(l) => serialize_length(l),
        LengthPercentageOrCalc::Calc(calc) => serialize_calc_length_percentage(calc),
        LengthPercentageOrCalc::RelativeCalc(calc) => {
            serialize_relative_calc_length_percentage(calc)
        }
    }
}

fn serialize_text_underline_offset(value: &TextUnderlineOffset) -> String {
    match value {
        TextUnderlineOffset::Auto => "auto".to_owned(),
        TextUnderlineOffset::Length(length) => serialize_length(length),
        TextUnderlineOffset::Calc(calc) if calc.em == 0.0 => {
            serialize_calc_length_percentage(&CalcLengthPercentage {
                percent: calc.percent,
                px: calc.px,
            })
        }
        TextUnderlineOffset::Calc(calc) => {
            let terms = [
                (calc.percent, serialize_percentage(calc.percent.abs())),
                (calc.em, serialize_dimension(calc.em.abs(), "em")),
                (calc.px, serialize_dimension(calc.px.abs(), "px")),
            ];
            let mut expression = String::new();
            for (coefficient, term) in terms {
                if coefficient == 0.0 {
                    continue;
                }
                if expression.is_empty() {
                    if coefficient.is_sign_negative() {
                        expression.push('-');
                    }
                } else if coefficient.is_sign_negative() {
                    expression.push_str(" - ");
                } else {
                    expression.push_str(" + ");
                }
                expression.push_str(&term);
            }
            if expression.is_empty() {
                expression.push_str("0px");
            }
            format!("calc({expression})")
        }
    }
}

/// `<alpha-value>` serialization for legacy `rgba()`: finds the shortest
/// decimal that re-quantizes, via [`channel_to_u8`], back to the same u8.
/// `channel_to_u8` already discarded the original alpha precision when
/// parsing, so naive `alpha as f32 / 255.0` division does not reproduce
/// clean expected decimals (e.g. u8 128 -> 0.50196..., not "0.5"). Any u8
/// alpha's rounding bucket under `channel_to_u8` spans ~1/255 (~0.00392),
/// wider than a 3-decimal-place grid step (0.001), so a grid search up to 3
/// decimal places always finds a match.
pub(crate) fn serialize_alpha_channel(alpha: u8) -> String {
    let exact = f64::from(alpha) / 255.0;
    for digits in 0..=3 {
        let scale = 10f64.powi(digits);
        let rounded = (exact * scale).round() / scale;
        if channel_to_u8(rounded as f32) == alpha {
            return serialize_number(rounded as f32);
        }
    }
    unreachable!("a 3-decimal-place grid always round-trips through channel_to_u8")
}

pub(crate) fn serialize_number(value: f32) -> String {
    format_css_number(value)
}

/// Serializes `aspect-ratio` as `[auto] [<w> / <h>]`: `auto` first, and a
/// lone number written out as `<number> / 1` (CSS Box Sizing 4 §5.1).
fn serialize_aspect_ratio(value: AspectRatioValue) -> String {
    let ratio = value.ratio.map(|(width, height)| {
        format!("{} / {}", serialize_number(width), serialize_number(height))
    });
    match (value.auto, ratio) {
        (true, Some(ratio)) => format!("auto {ratio}"),
        (false, Some(ratio)) => ratio,
        (_, None) => "auto".to_owned(),
    }
}

/// Serializes a [`CssColor`] as legacy `rgb()`/`rgba()` notation. CSS Color 4
/// §5.1 "The RGB functions" makes `rgb()`/`rgba()` aliases sharing one
/// grammar, and legacy syntax always serializes via comma-separated
/// `rgb()`/`rgba()` (§"Serializing color values").
pub(crate) fn serialize_css_color(color: &CssColor) -> String {
    if color.a == 255 {
        format!("rgb({}, {}, {})", color.r, color.g, color.b)
    } else {
        format!(
            "rgba({}, {}, {}, {})",
            color.r,
            color.g,
            color.b,
            serialize_alpha_channel(color.a)
        )
    }
}

fn parse_color_entirely(raw_value: &str) -> Option<CssColor> {
    let mut input = ParserInput::new(raw_value);
    let mut parser = Parser::new(&mut input);
    parser
        .parse_entirely(|i| -> Result<CssColor, ParseError<'_, ()>> {
            parse_color(i).ok_or_else(|| i.new_custom_error(()))
        })
        .ok()
}

/// Serializes a single-value `<color>` property's specified value directly
/// from its raw CSS text, for the property names whose `PropertyValue`
/// payload is a bare [`CssColor`] or a `CurrentColor`-wrapping enum around
/// one: `color`, `background-color`, the four physical `border-*-color`
/// longhands, `text-decoration-color`, `outline-color`. `border-color`'s
/// `<color>{1,4}` shorthand goes through [`serialize_border_color_shorthand`]
/// instead, since it is several raw `<color>` values, not one.
///
/// CSS Color 4 "Serializing color values" gives three different
/// serializations depending on how a color was written, and the parsed
/// `PropertyValue` alone cannot tell them apart — a resolved
/// `CssColor{255,0,0,255}` could have come from `red`, `#ff0000`, or
/// `rgb(255,0,0)`, three different correct serializations:
///
/// - keyword syntax (named colors, `transparent`, `currentcolor`, system
///   colors) serializes as the keyword itself, lowercased;
/// - legacy functional syntax (hex notation, `rgb()`, `rgba()`, `hsl()`,
///   `hsla()`, `hwb()`) always canonicalizes to comma-separated
///   `rgb()`/`rgba()`;
/// - anything else (modern functional syntax: `lab()`, `lch()`, `oklab()`,
///   `oklch()`, `color()`, `color-mix()`, `color-layers()`,
///   `light-dark()`, `contrast-color()`, relative `from` forms) must
///   preserve its own functional notation, which a resolved `CssColor`'s
///   u8 sRGB triple cannot represent — deliberately returns `None` here
///   (falls back to echo) until a color-space-aware value model exists.
///
/// This re-parses `raw_value` directly rather than going through
/// [`serialize_value`], because the syntax classification above happens
/// before `parse_color` collapses everything to `CssColor` — recovering it
/// from the already-parsed `PropertyValue` is not possible without
/// changing `CssColor`/`PropertyValue`'s shape, which is public API used
/// well beyond this parser (cascade, paint, and downstream consumers).
#[doc(hidden)]
pub fn serialize_color_value(name: &str, raw_value: &str) -> Option<String> {
    if !matches!(
        name,
        "color"
            | "border-color"
            | "background-color"
            | "border-top-color"
            | "border-right-color"
            | "border-bottom-color"
            | "border-left-color"
            | "text-decoration-color"
            | "outline-color"
    ) {
        return None;
    }
    // Lab-family serialization enters its own math parser, while border
    // shorthand serialization calls the color parser directly. Guard both
    // before any recursive parse, even without declaration validation.
    if !css_component_values_are_bounded(raw_value) {
        return None;
    }
    if name == "border-color" {
        return serialize_border_color_shorthand(raw_value);
    }
    serialize_one_color(raw_value)
}

struct LabFamilySpec {
    function_name: &'static str,
    lightness_scale: f64,
    lightness_max: f64,
    second_scale: f64,
    second_clamp_min: Option<f64>,
    third_kind: ThirdComponentKind,
}

enum ThirdComponentKind {
    Cartesian,
    Angle,
}

const LAB_FAMILY_SPECS: &[LabFamilySpec] = &[
    LabFamilySpec {
        function_name: "lab",
        lightness_scale: 100.0,
        lightness_max: 100.0,
        second_scale: 125.0,
        second_clamp_min: None,
        third_kind: ThirdComponentKind::Cartesian,
    },
    LabFamilySpec {
        function_name: "oklab",
        lightness_scale: 1.0,
        lightness_max: 1.0,
        second_scale: 0.4,
        second_clamp_min: None,
        third_kind: ThirdComponentKind::Cartesian,
    },
    LabFamilySpec {
        function_name: "lch",
        lightness_scale: 100.0,
        lightness_max: 100.0,
        second_scale: 150.0,
        second_clamp_min: Some(0.0),
        third_kind: ThirdComponentKind::Angle,
    },
    LabFamilySpec {
        function_name: "oklch",
        lightness_scale: 1.0,
        lightness_max: 1.0,
        second_scale: 0.4,
        second_clamp_min: Some(0.0),
        third_kind: ThirdComponentKind::Angle,
    },
];

/// One `<lab()>`/`<lch()>`/`<oklab()>`/`<oklch()>` component: either the
/// literal `none` keyword, or a value to scale/clamp/serialize.
enum LabComponent {
    None,
    /// A bare number/percentage/angle — gets its function's scale factor
    /// and clamp range applied at serialize time.
    Plain(CalcNode),
    /// A `calc(...)`-wrapped value. Per the real corpus (e.g.
    /// `lab(200 calc(50%) 0.5)` -> `lab(100 calc(50%) 0.5)`: the bare `200`
    /// clamps to `100`, but `calc(50%)` serializes unchanged, without the
    /// lightness scale factor or clamp applied), a `calc()`-authored
    /// component is serialized as-is — no scaling, no clamping.
    Calc(CalcNode),
}

fn parse_lab_component(
    input: &mut Parser<'_, '_>,
    unit_kind: CalcUnitKind,
) -> Option<LabComponent> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Some(LabComponent::None);
    }
    let start = input.state();
    let is_calc = input
        .try_parse(|i| match i.next() {
            Ok(Token::Function(name)) if name.eq_ignore_ascii_case("calc") => Ok(()),
            _ => Err(()),
        })
        .is_ok();
    input.reset(&start);
    let node = parse_calc_or_plain(input, unit_kind)?;
    Some(if is_calc {
        LabComponent::Calc(node)
    } else {
        LabComponent::Plain(node)
    })
}

/// Tries `preferred_unit_kind` first, then falls back to a plain number —
/// covers every lab-family component's grammar, which always accepts
/// `<number>` in addition to its own preferred unit (percentage for L/a/b/
/// C/alpha, angle for hue).
fn parse_lab_component_preferring(
    input: &mut Parser<'_, '_>,
    preferred_unit_kind: CalcUnitKind,
) -> Option<LabComponent> {
    let start = input.state();
    if let Some(component) = parse_lab_component(input, preferred_unit_kind) {
        return Some(component);
    }
    input.reset(&start);
    parse_lab_component(input, CalcUnitKind::Number)
}

/// Scales and clamps a parsed component per the given scale/clamp range,
/// returning its final serialized text (either `none`, a folded/reordered
/// `calc(...)`, or a plain number). Only a fully-resolved constant
/// Number/Percentage/Angle gets the scale factor and clamp applied — an
/// unresolved (font-relative) calc() expression can't be scaled here since
/// its real value isn't known until used-value time; the real corpus never
/// asks this module to scale+reorder in the same value.
fn serialize_lab_component(
    component: &LabComponent,
    scale: f64,
    clamp_min: Option<f64>,
    clamp_max: Option<f64>,
    is_angle: bool,
) -> String {
    let node = match component {
        LabComponent::None => return "none".to_owned(),
        LabComponent::Calc(node) if is_angle => return serialize_calc_node_as_angle(node),
        LabComponent::Calc(node) => return serialize_calc_node(node),
        LabComponent::Plain(node) => node,
    };
    // A hue's bare `<number>` (no `deg` suffix, e.g. `lch(10 20 -700)`)
    // still needs the [0, 360) normalization a `CalcNode::Angle` gets —
    // the grammar treats a unitless hue as degrees.
    let scaled = match node {
        CalcNode::Percentage(v) => Some(v / 100.0 * scale),
        CalcNode::Number(v) if is_angle => Some(v.rem_euclid(360.0)),
        CalcNode::Number(v) => Some(*v),
        CalcNode::Angle(v) => Some(v.rem_euclid(360.0)),
        _ => None,
    };
    let Some(mut value) = scaled else {
        return serialize_calc_node(node);
    };
    if let Some(min) = clamp_min {
        value = value.max(min);
    }
    if let Some(max) = clamp_max {
        value = value.min(max);
    }
    serialize_calc_number(value)
}

fn serialize_lab_family_function(spec: &LabFamilySpec, raw_value: &str) -> Option<String> {
    let mut input = ParserInput::new(raw_value);
    let mut parser = Parser::new(&mut input);

    let start = parser.state();
    let is_relative = parser
        .try_parse(|i| -> Result<(), ParseError<'_, ()>> {
            i.expect_function_matching(spec.function_name)?;
            i.parse_nested_block(|nested| -> Result<(), ParseError<'_, ()>> {
                nested
                    .try_parse(|n| n.expect_ident_matching("from"))
                    .map_err(|_| nested.new_custom_error(()))
            })
        })
        .is_ok();
    if is_relative {
        return None; // relative color syntax, e.g. `lab(from red l a b)`
    }
    parser.reset(&start);

    parser.expect_function_matching(spec.function_name).ok()?;
    parser
        .parse_nested_block(|nested| -> Result<String, ParseError<'_, ()>> {
            let lightness = parse_lab_component_preferring(nested, CalcUnitKind::Percentage)
                .ok_or_else(|| nested.new_custom_error(()))?;
            let second = parse_lab_component_preferring(nested, CalcUnitKind::Percentage)
                .ok_or_else(|| nested.new_custom_error(()))?;
            let third_unit = match spec.third_kind {
                ThirdComponentKind::Cartesian => CalcUnitKind::Percentage,
                ThirdComponentKind::Angle => CalcUnitKind::Angle,
            };
            let third = parse_lab_component_preferring(nested, third_unit)
                .ok_or_else(|| nested.new_custom_error(()))?;

            let alpha = if nested.try_parse(|i| i.expect_delim('/')).is_ok() {
                Some(
                    parse_lab_component_preferring(nested, CalcUnitKind::Percentage)
                        .ok_or_else(|| nested.new_custom_error(()))?,
                )
            } else {
                None
            };

            if !nested.is_exhausted() {
                return Err(nested.new_custom_error(()));
            }

            let is_angle_third = matches!(spec.third_kind, ThirdComponentKind::Angle);
            let lightness_text = serialize_lab_component(
                &lightness,
                spec.lightness_scale,
                Some(0.0),
                Some(spec.lightness_max),
                false,
            );
            let second_text = serialize_lab_component(
                &second,
                spec.second_scale,
                spec.second_clamp_min,
                None,
                false,
            );
            let third_scale = match spec.third_kind {
                ThirdComponentKind::Cartesian => spec.second_scale,
                ThirdComponentKind::Angle => 1.0,
            };
            let third_text =
                serialize_lab_component(&third, third_scale, None, None, is_angle_third);

            let function_name = spec.function_name;
            let mut result = format!("{function_name}({lightness_text} {second_text} {third_text}");
            if let Some(alpha) = alpha {
                let alpha_text = serialize_lab_component(&alpha, 1.0, Some(0.0), Some(1.0), false);
                if alpha_text != "1" {
                    result.push_str(&format!(" / {alpha_text}"));
                }
            }
            result.push(')');
            Ok(result)
        })
        .ok()
}

/// The single-`<color>`-value classification logic behind
/// [`serialize_color_value`], factored out so
/// [`serialize_border_color_shorthand`] can apply it to each of its
/// shorthand's 1-4 components individually.
fn serialize_one_color(raw_value: &str) -> Option<String> {
    let mut input = ParserInput::new(raw_value);
    let mut parser = Parser::new(&mut input);
    let leading_token = parser.next().ok()?.clone();

    match leading_token {
        Token::Ident(ident) => Some(ident.as_ref().to_ascii_lowercase()),
        Token::Hash(_) | Token::IDHash(_) => {
            parse_color_entirely(raw_value).map(|color| serialize_css_color(&color))
        }
        Token::Function(ref function_name)
            if matches!(
                function_name.to_ascii_lowercase().as_str(),
                "rgb" | "rgba" | "hsl" | "hsla" | "hwb"
            ) =>
        {
            // CSS Color 4's relative color syntax lets a `from` clause
            // appear inside any of these legacy function names (e.g.
            // `rgb(from contrast-color(blue) r g b)`); its resolved
            // value must serialize back using the origin's own
            // notation, which a resolved `CssColor`'s u8 sRGB triple
            // loses just like the modern-syntax cases below. Peek past
            // the function name for a leading `from` keyword before
            // treating this as ordinary legacy syntax.
            //
            // `parse_nested_block` requires its closure to consume the
            // whole block (it is `parse_entirely` under the hood) or it
            // reports that as an error — irrelevant here, since we only
            // want to peek at the leading token. Capture the answer via
            // a side effect set before that exhaustion check runs, and
            // discard the block result itself.
            let mut is_relative = false;
            let _: Result<(), ParseError<'_, ()>> = parser.parse_nested_block(|nested| {
                is_relative = nested
                    .try_parse(|i| i.expect_ident_matching("from"))
                    .is_ok();
                Ok(())
            });
            if is_relative {
                None
            } else {
                parse_color_entirely(raw_value).map(|color| serialize_css_color(&color))
            }
        }
        Token::Function(ref function_name)
            if matches!(
                function_name.to_ascii_lowercase().as_str(),
                "lab" | "lch" | "oklab" | "oklch"
            ) =>
        {
            let name = function_name.to_ascii_lowercase();
            let spec = LAB_FAMILY_SPECS
                .iter()
                .find(|spec| spec.function_name == name)?;
            serialize_lab_family_function(spec, raw_value)
        }
        _ => None,
    }
}

/// Serializes `border-color`'s `<color>{1,4}` shorthand from its raw CSS
/// text. Splits it into its 1-4 authored `<color>` components using the
/// real parser (not a whitespace split — a legacy functional color like
/// `rgb(0 0 255)` contains internal spaces a naive split would misread as
/// component boundaries), classifies each component via
/// [`serialize_one_color`], expands them to the four physical positions per
/// the CSS box-model shorthand rule, and re-collapses using the same 1/2/3
/// -value rule `serialize_sides` applies to typed values — but by string
/// equality of the already-serialized components.
///
/// This can miss collapsing two components that are the same color written
/// in different syntax (e.g. `red` and `#ff0000` both resolve to the same
/// `CssColor`, but serialize to different strings and so compare unequal
/// here). No known WPT fixture exercises that case; catching it would need
/// each component's `BorderColor`-equivalent resolved value alongside its
/// serialized string, not just the string.
fn serialize_border_color_shorthand(raw_value: &str) -> Option<String> {
    let mut input = ParserInput::new(raw_value);
    let mut parser = Parser::new(&mut input);

    let mut components: Vec<String> = Vec::with_capacity(4);
    while !parser.is_exhausted() {
        let start = parser.position();
        parse_color_float(&mut parser, 0)?;
        let component = parser.slice_from(start);
        components.push(serialize_one_color(component)?);
    }

    let resolved: [&str; 4] = match components.len() {
        1 => [
            &components[0],
            &components[0],
            &components[0],
            &components[0],
        ],
        2 => [
            &components[0],
            &components[1],
            &components[0],
            &components[1],
        ],
        3 => [
            &components[0],
            &components[1],
            &components[2],
            &components[1],
        ],
        4 => [
            &components[0],
            &components[1],
            &components[2],
            &components[3],
        ],
        // 0 (empty input) or 5+ components are not valid `border-color`
        // syntax; a caller that pre-validated via `parse_value` never
        // reaches this, but `serialize_color_value` is `pub` and re-parses
        // `raw_value` independently of any such validation, so this reports
        // the mismatch as `None` rather than panicking on a malformed
        // direct call.
        _ => return None,
    };
    let [top, right, bottom, left] = resolved;

    Some(if top == right && right == bottom && bottom == left {
        top.to_owned()
    } else if top == bottom && right == left {
        format!("{top} {right}")
    } else if right == left {
        format!("{top} {right} {bottom}")
    } else {
        format!("{top} {right} {bottom} {left}")
    })
}

/// Collapses a [`Sides`] value using the CSS box-model 1-4 value
/// serialization rule (CSS Box 3 §3.2 / §4.2, the shorthand's own
/// serialization algorithm): all four equal -> one value; top==bottom and
/// left==right -> two values; left==right only -> three values; otherwise
/// four values, in top/right/bottom/left order.
pub(crate) fn serialize_sides<T: PartialEq>(
    sides: &Sides<T>,
    serialize: impl Fn(&T) -> String,
) -> String {
    let top = serialize(&sides.top);
    let right = serialize(&sides.right);
    let bottom = serialize(&sides.bottom);
    let left = serialize(&sides.left);
    if sides.top == sides.right && sides.top == sides.bottom && sides.top == sides.left {
        top
    } else if sides.top == sides.bottom && sides.right == sides.left {
        format!("{top} {right}")
    } else if sides.right == sides.left {
        format!("{top} {right} {bottom}")
    } else {
        format!("{top} {right} {bottom} {left}")
    }
}

/// Serializes `column-rule`, `row-rule` or `rule` from its raw text `value`
/// (CSS Gaps 1 section 5.4): each `<gap-rule>`, inside `repeat()` or not,
/// lists its width, style and color in that order and leaves out those at
/// their initial value, or is `medium` when all are. `None` for any other
/// property or a value that does not parse.
#[doc(hidden)]
pub fn serialize_gap_rule_value(name: &str, value: &str) -> Option<String> {
    if !matches!(name, "column-rule" | "row-rule" | "rule")
        || !css_component_values_are_bounded(value)
    {
        return None;
    }
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    parser.parse_entirely(gap_rule_items).ok()
}

fn gap_rule_items<'i>(input: &mut Parser<'i, '_>) -> Result<String, ParseError<'i, ()>> {
    let items = input.parse_comma_separated(|item| {
        if item
            .try_parse(|i| i.expect_function_matching("repeat"))
            .is_err()
        {
            return gap_rule_text(item);
        }
        item.parse_nested_block(|inner| {
            let count = if inner.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
                "auto".to_owned()
            } else {
                inner.expect_integer()?.to_string()
            };
            inner.expect_comma()?;
            let rules = inner.parse_comma_separated(gap_rule_text)?;
            Ok(format!("repeat({count}, {})", rules.join(", ")))
        })
    })?;
    Ok(items.join(", "))
}

/// One `<gap-rule>`, its components in canonical order.
fn gap_rule_text<'i>(input: &mut Parser<'i, '_>) -> Result<String, ParseError<'i, ()>> {
    use super::parse::{parse_border_color, parse_border_style_side, parse_border_width_side};
    let (mut width, mut style, mut color) = (None, None, None);
    loop {
        let start = input.position();
        let text = |input: &Parser<'_, '_>| input.slice_from(start).trim().to_owned();
        if width.is_none()
            && input
                .try_parse(|i| parse_border_width_side(i).ok_or(()))
                .is_ok()
        {
            width = Some(text(input));
        } else if style.is_none()
            && let Ok(value) = input.try_parse(|i| parse_border_style_side(i).ok_or(()))
        {
            style = Some(value);
        } else if color.is_none()
            && let Ok(value) = input.try_parse(|i| parse_border_color(i).ok_or(()))
        {
            let source = text(input);
            color = Some((value, serialize_one_color(&source).unwrap_or(source)));
        } else {
            break;
        }
    }
    input.expect_exhausted()?;
    if width.is_none() && style.is_none() && color.is_none() {
        return Err(input.new_custom_error(()));
    }
    let mut parts = Vec::new();
    parts.extend(width.filter(|width| !width.eq_ignore_ascii_case("medium")));
    parts.extend(
        style
            .filter(|style| *style != BorderStyle::None)
            .map(|style| style.as_css_str().to_owned()),
    );
    parts.extend(
        color
            .filter(|(color, _)| *color != BorderColor::CurrentColor)
            .map(|(_, text)| text),
    );
    Ok(if parts.is_empty() {
        "medium".to_owned()
    } else {
        parts.join(" ")
    })
}

/// Serializes one gap rule inset, or `None` for a `calc()`, which keeps its
/// authored text.
fn serialize_gap_rule_inset(inset: &LengthOrNormal) -> Option<String> {
    match inset {
        LengthOrNormal::Length(length) => Some(serialize_length(length)),
        LengthOrNormal::Normal => Some("overlap-join".to_owned()),
        LengthOrNormal::Calc(_) => None,
    }
}

/// Serializes the inset shorthands of the gap rules (CSS Gaps 1 §4.4). A
/// pair collapses to one value when its two values are equal, and the full
/// `edge edge / interior interior` form collapses only when all four are; a
/// shorthand of both axes needs the same values in each. Other gap rule
/// shorthands keep their authored text.
fn serialize_gap_rule_shorthand(shorthand: &GapRuleShorthand) -> Option<String> {
    let values = shorthand
        .longhands
        .iter()
        .map(|longhand| match longhand {
            PropertyValue::GapRuleInset(_, inset) => serialize_gap_rule_inset(inset),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let both_axes = matches!(
        shorthand.key,
        PropertyKey::RuleEdgeInset
            | PropertyKey::RuleInteriorInset
            | PropertyKey::RuleInsetStart
            | PropertyKey::RuleInsetEnd
            | PropertyKey::RuleInset
    );
    let values = if both_axes {
        let (column, row) = values.split_at(values.len() / 2);
        if column != row {
            return None;
        }
        column
    } else {
        &values[..]
    };
    match values {
        [start, end] if start == end => Some(start.clone()),
        [start, end] => Some(format!("{start} {end}")),
        [first, ..] if values.iter().all(|value| value == first) => Some(first.clone()),
        [edge_start, edge_end, interior_start, interior_end] => Some(format!(
            "{edge_start} {edge_end} / {interior_start} {interior_end}"
        )),
        _ => None,
    }
}

/// Collapses a [`StartEnd`] value using the CSS Logical Properties 2-value
/// shorthand serialization rule: `start == end` -> one value, else two,
/// in start/end order.
pub(crate) fn serialize_start_end<T: PartialEq>(
    pair: &StartEnd<T>,
    serialize: impl Fn(&T) -> String,
) -> String {
    let start = serialize(&pair.start);
    let end = serialize(&pair.end);
    if pair.start == pair.end {
        start
    } else {
        format!("{start} {end}")
    }
}

/// Serializes `overflow-clip-margin` in its shortest form: the box before the
/// length, `padding-box` and a zero length left out unless both are (CSS
/// Overflow 4 §3.2; CSSOM shortest serialization).
fn serialize_overflow_clip_margin(margin: &OverflowClipMargin) -> String {
    let visual_box = match margin.visual_box {
        Some(VisualBox::ContentBox) => Some("content-box"),
        Some(VisualBox::BorderBox) => Some("border-box"),
        _ => None,
    };
    let zero = margin.offset.payload() == 0.0;
    match (visual_box, zero) {
        (Some(visual_box), true) => visual_box.to_owned(),
        (Some(visual_box), false) => format!("{visual_box} {}", serialize_length(&margin.offset)),
        (None, _) => serialize_length(&margin.offset),
    }
}

/// `corner-shape` as its shortest form: the bottom left value is left out
/// when it repeats the top right one, the bottom right when it repeats the
/// top left, and the top right when it repeats the top left.
fn serialize_corner_shapes(shapes: &[CornerShape; 4]) -> String {
    let [top_left, top_right, bottom_right, bottom_left] = *shapes;
    let count = if bottom_left != top_right {
        4
    } else if bottom_right != top_left {
        3
    } else if top_right != top_left {
        2
    } else {
        1
    };
    shapes[..count]
        .iter()
        .map(|shape| shape.to_css_string())
        .collect::<Vec<_>>()
        .join(" ")
}
